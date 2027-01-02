//! Import genuinely foreign, narrowly supported ADM v1 held-point object
//! BW64 into a portable native mono project. CHNA, not XML/list/ID order,
//! binds physical PCM columns. Original is preserved byte-for-byte.
use super::*;

const MAX_ANCILLARY: u64 = 1 << 20;
const MAX_CHUNKS: usize = 64;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Import {
    path: String,
    expected_sha256: String,
    dest_dir: String,
    #[serde(deserialize_with = "clock_sample")]
    record_start_sample: u64,
    #[serde(deserialize_with = "clock_sample")]
    record_zero_bwf_time_reference: u64,
}
struct Foreign {
    bytes: u64,
    frames: u64,
    channels: usize,
    data_at: u64,
    data_bytes: u64,
    data_sha: String,
    chna: Vec<u8>,
    xml: Vec<u8>,
}
fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn exact_read(f: &mut File, n: usize) -> Result<Vec<u8>, String> {
    let mut b = vec![0; n];
    f.read_exact(&mut b).map_err(io)?;
    Ok(b)
}
fn fixed<const N: usize>(f: &mut File) -> Result<[u8; N], String> {
    let mut b = [0; N];
    f.read_exact(&mut b).map_err(io)?;
    Ok(b)
}
fn pcm_format(b: &[u8]) -> Result<usize, String> {
    if !matches!(b.len(), 16 | 18 | 40) {
        return Err("unsupported foreign ADM fmt extent".into());
    }
    let c = le16(&b[2..]) as usize;
    if !(1..=16).contains(&c)
        || le32(&b[4..]) as u64 != RATE
        || le32(&b[8..]) as usize != RATE as usize * c * 3
        || le16(&b[12..]) as usize != c * 3
        || le16(&b[14..]) != 24
    {
        return Err("foreign ADM requires 1..16 PCM24 objects at native 48 kHz".into());
    }
    match (le16(b), b.len()) {
        (1, 16) => Ok(c),
        (1, 18) if le16(&b[16..]) == 0 => Ok(c),
        (0xfffe, 40)
            if le16(&b[16..]) == 22
                && le16(&b[18..]) == 24
                && le32(&b[20..]) == 0
                && b[24..] == [1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113] =>
        {
            Ok(c)
        }
        _ => Err("foreign ADM requires PCM24 object essence without a speaker mask".into()),
    }
}
/// BW64 layout may put AXML after the audio, and CHNA/reference rows in
/// arbitrary order. Independently check every chunk boundary incl padding.
fn scan(path: &Path) -> Result<Foreign, String> {
    let (mut f, stamp) = guarded_input(path)?;
    let outer = fixed::<12>(&mut f)?;
    if &outer[..4] != b"BW64" || le32(&outer[4..]) != u32::MAX || &outer[8..] != b"WAVE" {
        return Err("foreign ADM requires actual BW64 RIFF sentinel".into());
    }
    let ds = fixed::<36>(&mut f)?;
    if &ds[..4] != b"ds64"
        || le32(&ds[4..]) != 28
        || le64(&ds[8..]) != stamp.0 - 8
        || le32(&ds[32..]) != 0
    {
        return Err("foreign BW64 requires exact ds64 lengths and empty extended table".into());
    }
    let data_bytes = le64(&ds[16..]);
    let frames = le64(&ds[24..]);
    if !(48..=MAX_COUNT).contains(&frames)
        || !frames.is_multiple_of(48)
        || data_bytes == 0
        || data_bytes > stamp.0 - 48
    {
        return Err(
            "foreign ADM requires bounded programme frames in exact whole milliseconds".into(),
        );
    }
    let mut pos = 48u64;
    let mut count = None;
    let mut chna = None;
    let mut xml = None;
    let mut data = None;
    let mut ancillary = 0;
    let mut chunks = 0;
    while pos < stamp.0 {
        crate::guard::check();
        chunks += 1;
        if chunks > MAX_CHUNKS || stamp.0 - pos < 8 {
            return Err("foreign BW64 chunk count/extent exceeded".into());
        }
        let h = fixed::<8>(&mut f)?;
        pos += 8;
        let n32 = le32(&h[4..]);
        let tag = &h[..4];
        let n = if tag == b"data" {
            if n32 != u32::MAX {
                return Err("foreign BW64 data requires exact ds64 sentinel".into());
            }
            data_bytes
        } else {
            if n32 == u32::MAX {
                return Err("unsupported foreign BW64 extended chunk size".into());
            }
            n32 as u64
        };
        let next = pos
            .checked_add(n)
            .and_then(|v| v.checked_add(n % 2))
            .filter(|v| *v <= stamp.0)
            .ok_or("actual foreign BW64 chunk exceeds file extent")?;
        match tag {
            b"fmt " if count.is_none() && n <= 40 => {
                count = Some(pcm_format(&exact_read(&mut f, n as usize)?)?)
            }
            b"chna" if chna.is_none() && n <= 4 + 40 * 16 => {
                chna = Some(exact_read(&mut f, n as usize)?)
            }
            b"axml" if xml.is_none() && n > 0 && n <= MAX_MANIFEST as u64 => {
                xml = Some(exact_read(&mut f, n as usize)?)
            }
            b"data" if data.is_none() => {
                let mut sha = Sha256::new();
                let mut buf = vec![0; 65536];
                let mut left = n;
                while left > 0 {
                    crate::guard::check();
                    let k = left.min(buf.len() as u64) as usize;
                    f.read_exact(&mut buf[..k]).map_err(io)?;
                    sha.update(&buf[..k]);
                    left -= k as u64;
                }
                data = Some((pos, sha.finish_hex()));
            }
            b"JUNK" | b"PAD " => {
                ancillary += n;
                if ancillary > MAX_ANCILLARY {
                    return Err("foreign BW64 ancillary padding budget exceeded".into());
                }
                f.seek(SeekFrom::Start(pos + n)).map_err(io)?;
            }
            _ => {
                return Err(format!(
                    "unsupported or duplicate foreign BW64 chunk '{}'",
                    String::from_utf8_lossy(tag)
                ));
            }
        }
        if n % 2 == 1 && fixed::<1>(&mut f)?[0] != 0 {
            return Err("foreign BW64 requires zero chunk padding".into());
        }
        pos = next;
    }
    if f.read(&mut [0]).map_err(io)? != 0 || !unchanged(&f, path, stamp)? {
        return Err("foreign BW64 snapshot identity changed while scanning".into());
    }
    let channels = count.ok_or("foreign BW64 missing fmt")?;
    let (chna, xml) = (
        chna.ok_or("foreign BW64 missing CHNA")?,
        xml.ok_or("foreign BW64 missing AXML")?,
    );
    let (data_at, data_sha) = data.ok_or("foreign BW64 missing data")?;
    if frames.checked_mul(channels as u64 * 3) != Some(data_bytes)
        || frames
            .checked_mul(channels as u64)
            .is_none_or(|v| v > crate::guard::effective_limits().max_samples)
    {
        return Err(
            "foreign BW64 contradictory ds64 native sample count or active sample budget".into(),
        );
    }
    Ok(Foreign {
        bytes: stamp.0,
        frames,
        channels,
        data_at,
        data_bytes,
        data_sha,
        chna,
        xml,
    })
}
fn valid_id(id: &str, prefix: &str, n: usize) -> bool {
    id.strip_prefix(prefix).is_some_and(|s| {
        s.len() == n
            && s.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_lowercase())
            && s.bytes().any(|b| b != b'0')
    })
}
fn valid_track(id: &str) -> bool {
    id.len() == 14
        && id.get(..11).is_some_and(|s| valid_id(s, "AT_0001", 4))
        && id.get(11..12) == Some("_")
        && id.get(12..).is_some_and(|s| valid_id(s, "", 2))
}
fn valid_block(id: &str, channel: &str) -> bool {
    id.len() == 20
        && id.get(..11).is_some_and(|s| valid_id(s, "AB_0003", 4))
        && id.get(3..11) == channel.get(3..)
        && id.get(11..12) == Some("_")
        && id.get(12..).is_some_and(|s| valid_id(s, "", 8))
}
#[derive(Clone)]
struct Binding {
    physical: usize,
    uid: String,
    track: String,
    pack: String,
}
fn parse_chna(w: &Foreign) -> Result<Vec<Binding>, String> {
    let b = &w.chna;
    if b.len() != 4 + 40 * w.channels
        || le16(b) as usize != w.channels
        || le16(&b[2..]) as usize != w.channels
    {
        return Err("foreign ADM CHNA must bind each physical column exactly once".into());
    }
    let mut rows = Vec::new();
    let mut physical = BTreeSet::new();
    let mut uids = BTreeSet::new();
    let text =
        |v: &[u8]| String::from_utf8(v.to_vec()).map_err(|_| "foreign ADM CHNA invalid ID text");
    for r in b[4..].chunks_exact(40) {
        let i = le16(r) as usize;
        let uid = text(&r[2..14])?;
        let track = text(&r[14..28])?;
        let pack = text(&r[28..39])?;
        if !(1..=w.channels).contains(&i)
            || !physical.insert(i)
            || !uids.insert(uid.clone())
            || r[39] != 0
            || !valid_id(&uid, "ATU_", 8)
            || !valid_track(&track)
            || !valid_id(&pack, "AP_0003", 4)
        {
            return Err(
                "foreign ADM CHNA duplicate/invalid physical column, UID, track or object pack ID"
                    .into(),
            );
        }
        rows.push(Binding {
            physical: i,
            uid,
            track,
            pack,
        });
    }
    rows.sort_by_key(|r| r.physical);
    Ok(rows)
}
fn decimal_time(s: &str) -> Result<u64, String> {
    // Strict HH:MM:SS[.digits]; all sub-ms digits must be zero, never
    // round a foreign automation time into a different sample address.
    let mut fields = s.split(':');
    let h = fields.next().ok_or("invalid foreign ADM time")?;
    let m = fields.next().ok_or("invalid foreign ADM time")?;
    let s = fields.next().ok_or("invalid foreign ADM time")?;
    let two = |v: &str| {
        if v.len() == 2 && v.bytes().all(|x| x.is_ascii_digit()) {
            v.parse::<u64>().ok()
        } else {
            None
        }
    };
    let (h, m) = (
        two(h).ok_or("invalid foreign ADM hours")?,
        two(m).ok_or("invalid foreign ADM minutes")?,
    );
    let (whole, frac) = s.split_once('.').unwrap_or((s, ""));
    let sec = two(whole).ok_or("invalid foreign ADM seconds")?;
    if fields.next().is_some()
        || h >= 24
        || m >= 60
        || sec >= 60
        || frac.len() > 12
        || !frac.bytes().all(|b| b.is_ascii_digit())
        || frac
            .as_bytes()
            .get(3..)
            .is_some_and(|v| v.iter().any(|b| *b != b'0'))
    {
        return Err("foreign ADM time is not exact whole milliseconds".into());
    }
    let mut ms = 0u64;
    for i in 0..3 {
        ms = ms * 10 + u64::from(frac.as_bytes().get(i).copied().unwrap_or(b'0') - b'0');
    }
    Ok(((h * 3600 + m * 60 + sec) * 1000 + ms) * 48)
}
fn zero_decimal(s: &str) -> bool {
    let mut split = s.split('.');
    let a = split.next().unwrap_or("");
    !a.is_empty()
        && a.bytes().all(|b| b == b'0')
        && split
            .next()
            .is_none_or(|b| !b.is_empty() && b.bytes().all(|v| v == b'0'))
        && split.next().is_none()
}
type Node<'a, 'i> = roxmltree::Node<'a, 'i>;
fn shape(n: Node<'_, '_>, attrs: &[&str], tags: &[&str]) -> Result<(), String> {
    let ns = n.tag_name().namespace();
    if n.attributes()
        .any(|a| a.namespace().is_some() || !attrs.contains(&a.name()))
        || n.children().any(|c| {
            c.is_element()
                && (c.tag_name().namespace() != ns || !tags.contains(&c.tag_name().name()))
                || c.is_text() && c.text().is_some_and(|t| !t.trim().is_empty())
        })
    {
        return Err(format!(
            "unsupported foreign ADM metadata on {}",
            n.tag_name().name()
        ));
    }
    Ok(())
}
fn leaf<'a, 'i>(n: Node<'a, 'i>, attrs: &[&str]) -> Result<&'a str, String> {
    if n.attributes()
        .any(|a| a.namespace().is_some() || !attrs.contains(&a.name()))
        || n.children().count() != 1
        || !n.first_child().is_some_and(|c| c.is_text())
    {
        return Err(format!(
            "unsupported foreign ADM leaf {}",
            n.tag_name().name()
        ));
    }
    let x = n.text().ok_or("foreign ADM missing leaf value")?.trim();
    if x.is_empty() {
        return Err("foreign ADM empty leaf".into());
    }
    Ok(x)
}
fn children<'a, 'i>(n: Node<'a, 'i>, tag: &str) -> Vec<Node<'a, 'i>> {
    n.children()
        .filter(|c| {
            c.is_element()
                && c.tag_name().name() == tag
                && c.tag_name().namespace() == n.tag_name().namespace()
        })
        .collect()
}
fn one<'a, 'i>(n: Node<'a, 'i>, tag: &str) -> Result<Node<'a, 'i>, String> {
    let x = children(n, tag);
    if x.len() != 1 {
        return Err(format!(
            "foreign ADM requires exactly one {tag} reference/element"
        ));
    }
    Ok(x[0])
}
fn attr<'a, 'i>(n: Node<'a, 'i>, key: &str) -> Result<&'a str, String> {
    n.attribute(key)
        .ok_or_else(|| format!("foreign ADM missing {key}"))
}
fn link<'a, 'i>(n: Node<'a, 'i>, tag: &str) -> Result<&'a str, String> {
    leaf(one(n, tag)?, &[])
}
fn label(n: Node<'_, '_>, key: &str) -> Result<String, String> {
    let s = attr(n, key)?;
    if !name_ok(s) {
        return Err("foreign ADM bounded nonempty object/programme/format name required".into());
    }
    Ok(s.into())
}
fn types(n: Node<'_, '_>, label: &str, definition: &str) -> Result<(), String> {
    if n.attribute(label) != Some("0003") || n.attribute(definition) != Some("Objects") {
        return Err("foreign ADM profile admits only explicit point Objects packs/channels".into());
    }
    Ok(())
}
fn pcm(n: Node<'_, '_>) -> Result<(), String> {
    if n.attribute("formatLabel") != Some("0001") || n.attribute("formatDefinition") != Some("PCM")
    {
        return Err("foreign ADM requires native PCM stream/track format".into());
    }
    Ok(())
}
struct ForeignObject {
    binding: Binding,
    object: String,
    channel: String,
    stream: String,
    name: String,
    blocks: Vec<Block>,
}
struct Graph {
    programme: String,
    programme_id: String,
    content_id: String,
    objects: Vec<ForeignObject>,
}
/// All admitted graph elements must be used exactly once by the physical
/// CHNA bindings. No silent skipping of objects, gain, alternate language,
/// common definitions, shared packs, HOA, matrix or nested programmes.
fn graph(w: &Foreign, bindings: &[Binding]) -> Result<Graph, String> {
    let xml = std::str::from_utf8(&w.xml).map_err(|_| "foreign ADM AXML must be UTF-8")?;
    let doc =
        roxmltree::Document::parse(xml).map_err(|e| format!("foreign ADM AXML invalid: {e}"))?;
    let root = doc.root_element();
    if root.tag_name().name() != "ebuCoreMain"
        || !matches!(
            root.tag_name().namespace(),
            Some(
                "urn:ebu:metadata-schema:ebuCore_2014"
                    | "urn:ebu:metadata-schema:ebuCore_2015"
                    | "urn:ebu:metadata-schema:ebuCore_2016"
                    | "urn:ebu:metadata-schema:ebuCore_2017"
            )
        )
    {
        return Err("unsupported foreign ADM EBU XML namespace/root".into());
    }
    shape(root, &[], &["coreMetadata"])?;
    let core = one(root, "coreMetadata")?;
    shape(core, &[], &["format"])?;
    let format = one(core, "format")?;
    shape(format, &[], &["audioFormatExtended"])?;
    let ext = one(format, "audioFormatExtended")?;
    if !matches!(ext.attribute("version"), None | Some(PROFILE)) {
        return Err("foreign ADM requires ADM v1 or implicit legacy version".into());
    }
    let typespec = [
        ("audioProgramme", "audioProgrammeID", "APR_", 4),
        ("audioContent", "audioContentID", "ACO_", 4),
        ("audioObject", "audioObjectID", "AO_", 4),
        ("audioPackFormat", "audioPackFormatID", "AP_0003", 4),
        ("audioChannelFormat", "audioChannelFormatID", "AC_0003", 4),
        ("audioStreamFormat", "audioStreamFormatID", "AS_0001", 4),
        ("audioTrackFormat", "audioTrackFormatID", "AT_", 0),
        ("audioTrackUID", "UID", "ATU_", 8),
    ];
    let tags: Vec<_> = typespec.iter().map(|x| x.0).collect();
    shape(ext, &["version"], &tags)?;
    let mut table = BTreeMap::new();
    for (j, (tag, key, prefix, n)) in typespec.into_iter().enumerate() {
        let list = children(ext, tag);
        if list.len() != if j < 2 { 1 } else { w.channels } {
            return Err("foreign ADM requires one programme/content and one complete mono object graph per physical track".into());
        }
        for elem in list {
            let id = attr(elem, key)?;
            if !(if tag == "audioTrackFormat" {
                valid_track(id)
            } else {
                valid_id(id, prefix, n)
            }) || table.insert(id, elem).is_some()
            {
                return Err("foreign ADM duplicate or invalid graph ID".into());
            }
        }
    }
    let get = |id: &str, tag: &str| -> Result<Node<'_, '_>, String> {
        table
            .get(id)
            .copied()
            .filter(|n| n.tag_name().name() == tag)
            .ok_or_else(|| format!("foreign ADM dangling/mistyped {tag} reference {id}"))
    };
    let programme = one(ext, "audioProgramme")?;
    shape(
        programme,
        &["audioProgrammeID", "audioProgrammeName", "start", "end"],
        &["audioContentIDRef"],
    )?;
    let programme_name = label(programme, "audioProgrammeName")?;
    let p_id = attr(programme, "audioProgrammeID")?;
    if decimal_time(programme.attribute("start").unwrap_or("00:00:00"))? != 0
        || decimal_time(attr(programme, "end")?)? != w.frames
    {
        return Err(
            "foreign ADM programme relative clock/extent differs from native sample frames".into(),
        );
    }
    let content_id = link(programme, "audioContentIDRef")?;
    let content = get(content_id, "audioContent")?;
    shape(
        content,
        &["audioContentID", "audioContentName"],
        &["audioObjectIDRef"],
    )?;
    label(content, "audioContentName")?;
    let mut object_by_uid = BTreeMap::new();
    let mut listed = BTreeSet::new();
    let mut object_names = BTreeSet::new();
    for node in children(content, "audioObjectIDRef") {
        let id = leaf(node, &[])?;
        if !listed.insert(id) {
            return Err("foreign ADM duplicate audioObject reference".into());
        }
        let o = get(id, "audioObject")?;
        shape(
            o,
            &["audioObjectID", "audioObjectName", "start", "duration"],
            &["audioPackFormatIDRef", "audioTrackUIDRef"],
        )?;
        if !object_names.insert(label(o, "audioObjectName")?)
            || decimal_time(o.attribute("start").unwrap_or("00:00:00"))? != 0
            || decimal_time(attr(o, "duration")?)? != w.frames
        {
            return Err(
                "foreign ADM object names must be unique with full programme extent".into(),
            );
        }
        let uid = link(o, "audioTrackUIDRef")?;
        if object_by_uid.insert(uid, (id, o)).is_some() {
            return Err("foreign ADM shared audioTrackUID is unsupported".into());
        }
    }
    if listed.len() != w.channels {
        return Err("foreign ADM content does not bind every physical object exactly once".into());
    }
    let mut used = BTreeSet::new();
    let mut all_blocks = BTreeSet::new();
    let mut objects = Vec::new();
    for b in bindings {
        let (object_id, o) = object_by_uid
            .get(b.uid.as_str())
            .copied()
            .ok_or("foreign ADM CHNA UID has no unique object")?;
        if link(o, "audioPackFormatIDRef")? != b.pack {
            return Err("foreign ADM CHNA/object pack mismatch".into());
        }
        let uid = get(&b.uid, "audioTrackUID")?;
        shape(
            uid,
            &["UID", "sampleRate", "bitDepth"],
            &["audioTrackFormatIDRef", "audioPackFormatIDRef"],
        )?;
        if attr(uid, "sampleRate")? != "48000"
            || attr(uid, "bitDepth")? != "24"
            || link(uid, "audioTrackFormatIDRef")? != b.track
            || link(uid, "audioPackFormatIDRef")? != b.pack
        {
            return Err("foreign ADM UID/CHNA PCM format or pack/track mismatch".into());
        }
        let pack = get(&b.pack, "audioPackFormat")?;
        shape(
            pack,
            &[
                "audioPackFormatID",
                "audioPackFormatName",
                "typeLabel",
                "typeDefinition",
            ],
            &["audioChannelFormatIDRef"],
        )?;
        label(pack, "audioPackFormatName")?;
        types(pack, "typeLabel", "typeDefinition")?;
        let channel_id = link(pack, "audioChannelFormatIDRef")?;
        let channel = get(channel_id, "audioChannelFormat")?;
        shape(
            channel,
            &[
                "audioChannelFormatID",
                "audioChannelFormatName",
                "typeLabel",
                "typeDefinition",
            ],
            &["audioBlockFormat"],
        )?;
        label(channel, "audioChannelFormatName")?;
        types(channel, "typeLabel", "typeDefinition")?;
        let track = get(&b.track, "audioTrackFormat")?;
        shape(
            track,
            &[
                "audioTrackFormatID",
                "audioTrackFormatName",
                "formatLabel",
                "formatDefinition",
            ],
            &["audioStreamFormatIDRef"],
        )?;
        label(track, "audioTrackFormatName")?;
        pcm(track)?;
        let stream_id = link(track, "audioStreamFormatIDRef")?;
        let stream = get(stream_id, "audioStreamFormat")?;
        shape(
            stream,
            &[
                "audioStreamFormatID",
                "audioStreamFormatName",
                "formatLabel",
                "formatDefinition",
            ],
            &["audioTrackFormatIDRef", "audioChannelFormatIDRef"],
        )?;
        label(stream, "audioStreamFormatName")?;
        pcm(stream)?;
        if link(stream, "audioTrackFormatIDRef")? != b.track
            || link(stream, "audioChannelFormatIDRef")? != channel_id
        {
            return Err("foreign ADM contradictory PCM track/stream/channel graph".into());
        }
        for id in [object_id, &b.uid, &b.pack, channel_id, &b.track, stream_id] {
            if !used.insert(id) {
                return Err("foreign ADM shared object format graph is unsupported".into());
            }
        }
        let mut blocks = Vec::new();
        let mut covered = 0;
        let nodes = children(channel, "audioBlockFormat");
        if !(1..=MAX_BLOCKS).contains(&nodes.len()) {
            return Err("foreign ADM object position block budget exceeded".into());
        }
        for n in nodes {
            shape(
                n,
                &["audioBlockFormatID", "rtime", "duration"],
                &["position", "jumpPosition"],
            )?;
            let bid = attr(n, "audioBlockFormatID")?;
            if !valid_block(bid, channel_id)
                || !all_blocks.insert(bid)
                || all_blocks.len() > MAX_ALL_BLOCKS
            {
                return Err(
                    "foreign ADM duplicate/invalid position block ID or aggregate budget".into(),
                );
            }
            let start = decimal_time(attr(n, "rtime")?)?;
            let duration = decimal_time(attr(n, "duration")?)?;
            if start != covered || duration == 0 {
                return Err(
                    "foreign ADM held position blocks must be exactly contiguous and nonempty"
                        .into(),
                );
            }
            covered = covered
                .checked_add(duration)
                .ok_or("foreign ADM position block overflow")?;
            let jump = one(n, "jumpPosition")?;
            if leaf(jump, &["interpolationLength"])? != "1"
                || !zero_decimal(attr(jump, "interpolationLength")?)
            {
                return Err(
                    "foreign ADM requires explicit held positions with zero interpolation".into(),
                );
            }
            let mut positions = BTreeMap::new();
            for p in children(n, "position") {
                let coordinate = attr(p, "coordinate")?;
                if !matches!(coordinate, "azimuth" | "elevation" | "distance") {
                    return Err("foreign ADM admits polar point positions only".into());
                }
                let v = leaf(p, &["coordinate"])?
                    .parse::<f64>()
                    .map_err(|_| "invalid foreign ADM polar coordinate")?;
                if !v.is_finite() || positions.insert(coordinate, v).is_some() {
                    return Err("foreign ADM duplicate/nonfinite polar coordinate".into());
                }
            }
            let az = *positions
                .get("azimuth")
                .ok_or("foreign ADM missing azimuth")?;
            let el = *positions
                .get("elevation")
                .ok_or("foreign ADM missing elevation")?;
            let distance = positions.get("distance").copied().unwrap_or(1.); // ADM default
            if !(-180.0..=180.0).contains(&az)
                || !(-90.0..=90.0).contains(&el)
                || !(distance > 0. && distance <= 1.)
            {
                return Err("foreign ADM point position outside supported polar bounds".into());
            }
            blocks.push(Block {
                start_sample: start,
                sample_frames: duration,
                azimuth_deg: az,
                elevation_deg: el,
                distance,
            });
        }
        if covered != w.frames {
            return Err("foreign ADM position blocks must fill programme extent".into());
        }
        objects.push(ForeignObject {
            binding: b.clone(),
            object: object_id.into(),
            channel: channel_id.into(),
            stream: stream_id.into(),
            name: label(o, "audioObjectName")?,
            blocks,
        });
    }
    if used.len() + 2 != table.len() {
        return Err("foreign ADM graph has orphaned formats or objects".into());
    }
    Ok(Graph {
        programme: programme_name,
        programme_id: p_id.into(),
        content_id: content_id.into(),
        objects,
    })
}
fn mono_header(frames: u64, time: u64) -> Result<(Vec<u8>, Vec<u8>, Vec<u8>), String> {
    let mut f = vec![];
    f.extend(1u16.to_le_bytes());
    f.extend(1u16.to_le_bytes());
    f.extend((RATE as u32).to_le_bytes());
    f.extend((RATE as u32 * 3).to_le_bytes());
    f.extend(3u16.to_le_bytes());
    f.extend(24u16.to_le_bytes());
    let mut bext = vec![0; 602];
    let description = b"Kimo native ADM object extraction";
    bext[..description.len()].copy_from_slice(description);
    bext[256..260].copy_from_slice(b"Kimo");
    bext[338..346].copy_from_slice(&time.to_le_bytes());
    let mut h = b"RIFF\0\0\0\0WAVE".to_vec();
    chunk(&mut h, b"fmt ", &f)?;
    chunk(&mut h, b"bext", &bext)?;
    let data = u32::try_from(frames * 3).map_err(|_| "ADM mono RIFF extent overflow")?;
    h.extend(b"data");
    h.extend(data.to_le_bytes());
    let size = h.len() as u32 - 8 + data + data % 2;
    h[4..8].copy_from_slice(&size.to_le_bytes());
    Ok((h, f, bext))
}
fn extract(
    snapshot: &Path,
    stage: &Path,
    w: &Foreign,
    g: &Graph,
    time: u64,
) -> Result<Vec<Row>, String> {
    let (h, fmt, bext) = mono_header(w.frames, time)?;
    let mono_bytes = h.len() as u64 + w.frames * 3 + w.frames * 3 % 2;
    if w.bytes
        .checked_add(mono_bytes * w.channels as u64)
        .and_then(|v| v.checked_add(2 * MAX_MANIFEST as u64))
        .is_none_or(|v| v > MAX_PACKAGE_BYTES)
    {
        return Err("foreign ADM portable package exceeds bounded 512 MiB".into());
    }
    let mut rows = Vec::new();
    let mut files = Vec::new();
    let mut hashes = Vec::new();
    for o in &g.objects {
        let name = format!("object-{:02}.wav", o.binding.physical);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(stage.join(&name))
            .map_err(io)?;
        file.write_all(&h).map_err(io)?;
        files.push(file);
        hashes.push(Sha256::new());
        rows.push(Row {
            physical: o.binding.physical as u32,
            recorder: o.binding.physical as u32,
            declared: json!({"kind":"ADM object","uid":o.binding.uid}),
            uid: Some(o.binding.uid.clone()),
            origin_ref: None,
            path: name,
            label: o.name.clone(),
            bext: bext.clone(),
            ixml: vec![],
            fmt: fmt.clone(),
            pcm_hash: String::new(),
            wav_hash: String::new(),
            wav_bytes: mono_bytes,
            clock: None,
            asset: String::new(),
            track: String::new(),
            clip: String::new(),
        });
    }
    let (mut input, before) = guarded_input(snapshot)?;
    input.seek(SeekFrom::Start(w.data_at)).map_err(io)?;
    let align = w.channels * 3;
    crate::audio::reserve_audio(FRAME_BLOCK * (align + 3)).map_err(|e| e.to_string())?;
    let mut buf = vec![0; FRAME_BLOCK * align];
    let mut mono = vec![0; FRAME_BLOCK * 3];
    let mut left = w.frames;
    let mut data = Sha256::new();
    while left > 0 {
        crate::guard::check();
        let frames = left.min(FRAME_BLOCK as u64) as usize;
        let block = &mut buf[..frames * align];
        input.read_exact(block).map_err(io)?;
        data.update(block);
        for (i, file) in files.iter_mut().enumerate() {
            let words = &mut mono[..frames * 3];
            for (src, dst) in block.chunks_exact(align).zip(words.chunks_exact_mut(3)) {
                dst.copy_from_slice(&src[i * 3..i * 3 + 3]);
            }
            file.write_all(words).map_err(io)?;
            hashes[i].update(words);
        }
        left -= frames as u64;
    }
    if data.finish_hex() != w.data_sha || !unchanged(&input, snapshot, before)? {
        return Err("foreign ADM source payload changed during exact deinterleave".into());
    }
    for ((r, mut f), sha) in rows.iter_mut().zip(files).zip(hashes) {
        if w.frames * 3 % 2 == 1 {
            f.write_all(&[0]).map_err(io)?;
        }
        f.sync_all().map_err(io)?;
        drop(f);
        let path = stage.join(&r.path);
        let scan = wire::scan(&path, None)?;
        r.pcm_hash = sha.finish_hex();
        if scan.bytes != mono_bytes
            || scan.frames != w.frames
            || scan.pcm_hash != r.pcm_hash
            || scan.format.raw != fmt
            || scan.format.channels != 1
            || scan.format.rate != RATE as u32
            || scan.bext.raw != bext
            || scan.bext.reference != time
            || !scan.blocked.is_empty()
            || scan.ixml.is_some()
            || scan.rf64
        {
            return Err("reopened ADM mono BWF header or exact source words differ".into());
        }
        r.wav_hash = scan.hash;
        let clock = native_pcm::inspect_source(&path, scan.bytes, &r.wav_hash)?;
        if clock.rate != 48000
            || clock.bits != 24
            || clock.channels != 1
            || clock.float
            || clock.frames != w.frames
        {
            return Err("ADM mono native PCM clock reinspection differs".into());
        }
        r.clock = Some(clock);
    }
    Ok(rows)
}

fn run(s: &mut Session, a: &Value) -> Result<Value, String> {
    let req: Import = serde_json::from_value(a.clone())
        .map_err(|e| format!("invalid verified foreign ADM request: {e}"))?;
    if !digest(&req.expected_sha256)
        || !Path::new(&req.path).is_absolute()
        || req.path.contains('\0')
        || req.path.len() > 4096
    {
        return Err(
            "foreign ADM requires explicit absolute source path and full reviewed lowercase SHA256"
                .into(),
        );
    }
    let source = PathBuf::from(&req.path);
    let dst = publish::destination(&req.dest_dir)?;
    let mut stage = Stage::new(
        dst.parent()
            .ok_or("ADM import destination parent missing")?,
    )?;
    let original = stage.0.join("original.bw64.wav");
    let bytes = copy_hash(&source, Some(&original), &req.expected_sha256, None)?;
    let w = scan(&original)?;
    if bytes != w.bytes {
        return Err("foreign ADM snapshot extent changed".into());
    }
    let bindings = parse_chna(&w)?;
    let g = graph(&w, &bindings)?;
    let (end, time) = (
        req.record_start_sample
            .checked_add(w.frames)
            .filter(|v| *v <= 86400 * RATE)
            .ok_or("foreign ADM placement outside record day")?,
        req.record_zero_bwf_time_reference
            .checked_add(req.record_start_sample)
            .filter(|v| v.checked_add(w.frames).is_some_and(|v| v <= 86400 * RATE))
            .ok_or("foreign ADM BWF anchor outside day")?,
    );
    let mut rows = extract(&original, &stage.0, &w, &g, time)?;
    let mut project = create_project(
        &stage.0,
        &mut rows,
        48000,
        req.record_start_sample,
        w.frames,
        0,
        w.frames,
        s.project.fps,
        s.project.width,
        s.project.height,
    )?;
    project.name = g.programme.clone();
    for (t, r) in project.tracks.iter_mut().zip(&rows) {
        Arc::make_mut(&mut t.clips[0]).name = Some(r.label.clone());
    }
    let schema = crate::buildinfo::project_schema_version(&project);
    verify_project(
        &project,
        &rows,
        48000,
        req.record_start_sample,
        w.frames,
        0,
        schema,
    )?;
    #[derive(Serialize)]
    struct Saved<'a> {
        kimo: Option<Value>,
        #[serde(flatten)]
        project: &'a Project,
    }
    let project_bytes = serde_json::to_vec_pretty(&Saved {
        kimo: crate::buildinfo::saved_block_version(&mut None, schema),
        project: &project,
    })
    .map_err(|e| e.to_string())?;
    let project_path = stage.0.join("sound.kimo");
    let project_sha = write_exact(&project_path, &project_bytes)?;
    let stored = read_metadata(&project_path, project_bytes.len())?;
    let mut reopened: Project = serde_json::from_slice(&stored).map_err(|e| e.to_string())?;
    reopened.base_dir = Some(stage.0.clone());
    verify_project(
        &reopened,
        &rows,
        48000,
        req.record_start_sample,
        w.frames,
        0,
        schema,
    )?;
    if reopened.name != g.programme
        || reopened
            .tracks
            .iter()
            .zip(&rows)
            .any(|(t, r)| t.clips[0].name.as_deref() != Some(r.label.as_str()))
    {
        return Err("reopened ADM project programme/object names changed".into());
    }
    let bindings:Vec<_>=g.objects.iter().zip(&rows).map(|(o,r)|json!({"physical_track":o.binding.physical,"object_id":o.object,"track_uid":o.binding.uid,"track_format_id":o.binding.track,
        "pack_format_id":o.binding.pack,"channel_format_id":o.channel,"stream_format_id":o.stream,"name":o.name,"native_track_id":r.track,"native_clip_id":r.clip,"asset_id":r.asset,
        "file":r.path,"file_sha256":r.wav_hash,"file_bytes":r.wav_bytes,"pcm_sha256":r.pcm_hash,"position_blocks":o.blocks})).collect();
    let objects: Vec<_> = g
        .objects
        .iter()
        .zip(&rows)
        .map(|(o, r)| json!({"track_id":r.track,"name":o.name,"blocks":o.blocks}))
        .collect();
    let reexport = json!({"programme_name":g.programme,"record_start_sample":req.record_start_sample,"sample_frames":w.frames,
        "record_zero_bwf_time_reference":req.record_zero_bwf_time_reference.to_string(),"objects":objects});
    let map = json!({"schema":"kimo.foreign-adm-object-map.1","source":"original.bw64.wav","source_sha256":req.expected_sha256,
        "source_bytes":w.bytes,"source_pcm_sha256":w.data_sha,"chna_sha256":sha256_hex(&w.chna),"axml_sha256":sha256_hex(&w.xml),
        "source_programme_id":g.programme_id,"source_content_id":g.content_id,"programme_name":g.programme,
        "sample_rate":RATE,"sample_frames":w.frames,"record_start_sample":req.record_start_sample,"record_end_exclusive":end,
        "record_zero_bwf_time_reference":req.record_zero_bwf_time_reference,"record_time_reference":time,
        "project":"sound.kimo","project_sha256":project_sha,"project_schema_version":schema,"objects":bindings,"reexport_request_without_dest_dir":reexport,
        "object_positions_editable_in_map":true,"tracks_initially_muted":true,"positions_follow_timeline_edits_automatically":false,
        "speaker_rendered":false,"atmos_certified":false,"adm_profile_certified":false,"source_clock_inferred":false});
    let map_bytes = serde_json::to_vec_pretty(&map).map_err(|e| e.to_string())?;
    if project_bytes.len() > MAX_MANIFEST || map_bytes.len() > MAX_MANIFEST {
        return Err("ADM imported project/object metadata exceeds bound".into());
    }
    let map_path = stage.0.join("object-map.json");
    let map_sha = write_exact(&map_path, &map_bytes)?;
    // Reverify all staged member digests before the final live source hash.
    for r in &rows {
        copy_hash(&stage.0.join(&r.path), None, &r.wav_hash, Some(r.wav_bytes))?;
    }
    copy_hash(&original, None, &req.expected_sha256, Some(bytes))?;
    copy_hash(
        &project_path,
        None,
        &project_sha,
        Some(project_bytes.len() as u64),
    )?;
    copy_hash(&map_path, None, &map_sha, Some(map_bytes.len() as u64))?;
    copy_hash(&source, None, &req.expected_sha256, Some(bytes))?;
    publish::sync_dir(&stage.0)?;
    crate::guard::check();
    publish::publish(&stage.0, &dst)?;
    stage.1 = true;
    Ok(crate::buildinfo::stamp(
        json!({"directory":dst,"project":dst.join("sound.kimo"),"project_sha256":project_sha,
        "object_map":dst.join("object-map.json"),"object_map_sha256":map_sha,"object_count":w.channels,"sample_frames":w.frames,
        "objects":bindings,"reexport_request_without_dest_dir":reexport,"source_sha256":req.expected_sha256,"source_pcm_sha256":w.data_sha,
        "source_reverified":true,"original_byte_exact":true,"relative_pinned_native_objects":true,"tracks_initially_muted":true,
        "positions_follow_timeline_edits_automatically":false,"project_changed":false,"atmos_certified":false,"adm_profile_certified":false}),
    ))
}
pub(super) fn command() -> Command {
    let clock = json!({"oneOf":[{"type":"integer","minimum":0,"maximum":4147200000u64},{"type":"string","pattern":"^[0-9]{1,10}$"}]});
    let mut schema = obj(
        vec![
            ("path", s("absolute foreign BW64 source")),
            (
                "expected_sha256",
                json!({"type":"string","pattern":"^[a-f0-9]{64}$"}),
            ),
            (
                "dest_dir",
                s("new absolute portable native object project directory"),
            ),
            ("record_start_sample", clock.clone()),
            ("record_zero_bwf_time_reference", clock),
        ],
        &[
            "path",
            "expected_sha256",
            "dest_dir",
            "record_start_sample",
            "record_zero_bwf_time_reference",
        ],
    );
    schema["additionalProperties"] = json!(false);
    Command {
        name: "import_verified_native_adm_objects",
        description: "Import genuinely foreign reviewed ADM v1 BW64 point-object PCM24/48 kHz into a portable native Kimo sound project. Exact physical CHNA UID/track/stream/channel/pack/object graph (not XML/ID order), contiguous exact-ms held polar blocks, untouched original BW64 snapshot, exact separated mono BWFs, relative pinned native project lanes initially muted and editable object-map with native re-export arguments. Caller supplies exact record/BWF-origin anchor. Reopened project and actual member/source SHA verification before atomic create-only publication. No broad ADM import, automatic metadata retime, stereo downmix, live-project mutation or Atmos certification.",
        mutates: false,
        schema,
        run,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn foreign_clock_ids_and_pcm_masks_never_guess() {
        assert_eq!(decimal_time("00:02:00.00000").unwrap(), 5760000);
        assert_eq!(decimal_time("00:00:00.1").unwrap(), 4800);
        assert!(decimal_time("00:00:00.00001").is_err());
        assert!(valid_track("AT_0001F001_03"));
        assert!(!valid_track("AT_0001F001_00"));
        assert!(valid_block("AB_0003F001_00000004", "AC_0003F001"));
        assert!(!valid_block("AB_0003F002_00000004", "AC_0003F001"));
        assert!(zero_decimal("0.00000"));
        assert!(!zero_decimal("0.00001"));
        let mut f = fmt(3);
        assert_eq!(pcm_format(&f).unwrap(), 3);
        f[20] = 7;
        assert!(pcm_format(&f).is_err());
    }
}
