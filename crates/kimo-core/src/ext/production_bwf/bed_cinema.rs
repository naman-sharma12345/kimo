//! Plaintext SMPTE AS-DCP sound Track File from a reviewed native PCM24
//! 5.1 reel. Optional locally built/pinned CineCert bridge only. Native
//! verification independently parses actual KLV, descriptor, primer and
//! edit-unit index and rehashes the physical PCM; no DCP/package claim.
use super::*;
use std::process::{Command as Process, Stdio};
use std::time::Duration;

const SDK_VERSION: &str = "2.13.2";
const SDK_COMMIT: &str = "d53aac87d1e52d71bbc47631911e75e01e6ad328";
const ASSIGNMENT: &str = "060e2b340401010b0402021003010100";
const EDIT_SAMPLES: u64 = 2000;
const UNIT_BYTES: u64 = 36000;
const MAX_UNITS: u64 = 60000;
const PCM_KEY: &str = "060e2b34010201010d01030116010101";
const HEADER: &str = "060e2b34020501010d01020101020400";
const BODY: &str = "060e2b34020501010d01020101030400";
const FOOTER: &str = "060e2b34020501010d01020101040400";
const PRIMER: &str = "060e2b34020501010d01020101050100";
const WAVE_DESC: &str = "060e2b34025301010d01010101014800";
const SOURCE_PACKAGE: &str = "060e2b34025301010d01010101013700";
const INDEX: &str = "060e2b34025301010d01020101100100";
const RIP: &str = "060e2b34020501010d01020101110100";
const OP_ATOM: &str = "060e2b34040101020d01020110000000";
const WAVE_CONTAINER: &str = "060e2b34040101010d01030102060100";
const GENERIC_CONTAINER: &str = "060e2b34040101030d010301027f0100";
const FILL: &str = "060e2b34010101020301021001000000";
const PRIMER_TAGS: [(u16, &str); 9] = [
    (0x3001, "060e2b34010101010406010100000000"),
    (0x3002, "060e2b34010101010406010200000000"),
    (0x3004, "060e2b34010101020601010401020000"),
    (0x3d01, "060e2b34010101040402030304000000"),
    (0x3d03, "060e2b34010101050402030101010000"),
    (0x3d07, "060e2b34010101050402010104000000"),
    (0x3d09, "060e2b34010101050402030305000000"),
    (0x3d0a, "060e2b34010101050402030201000000"),
    (0x3d32, "060e2b34010101070402010105000000"),
];
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CinemaRequest {
    directory: String,
    expected_manifest_sha256: String,
    dest_dir: String,
    #[serde(default = "work_default")]
    max_work_mib: u64,
}
fn work_default() -> u64 {
    1024
}
#[derive(Deserialize)]
struct NativeReel {
    schema: String,
    container: String,
    encoding: Encoding,
    sample_rate: u64,
    record_start_sample: u64,
    record_end_exclusive: u64,
    record_zero_bwf_time_reference: u64,
    bwf_time_reference: u64,
    sample_frames: u64,
    cues: Vec<CinemaCue>,
    outputs: Vec<Value>,
    source_project_replayed: bool,
    routing_inferred: bool,
    loudness_certified: bool,
}
#[derive(Deserialize)]
struct CinemaCue {
    cue_index: usize,
    manifest_schema: String,
    expected_manifest_sha256: String,
    record_start_sample: u64,
    record_end_exclusive: u64,
    reel_start_sample: u64,
    bwf_time_reference: u64,
    sample_frames: u64,
    outputs: Vec<CinemaCueMember>,
}
#[derive(Deserialize)]
struct CinemaCueMember {
    layout: String,
    file_sha256: String,
    data_sha256: String,
}
#[derive(Deserialize)]
struct ReelMember {
    layout: String,
    file: String,
    file_bytes: u64,
    data_bytes: u64,
    file_sha256: String,
    header_sha256: String,
    data_sha256: String,
}
struct ReviewedCinema {
    root: PathBuf,
    manifest_bytes: u64,
    reel: NativeReel,
    member: ReelMember,
    rf64: bool,
    units: u64,
}
fn reviewed(req: &CinemaRequest, dst: &Path) -> Result<ReviewedCinema, String> {
    if !digest(&req.expected_manifest_sha256) {
        return Err(
            "cinema sound requires complete reviewed lowercase reel manifest SHA256".into(),
        );
    }
    let root = directory(&req.directory)?;
    if dst.starts_with(&root) || root.starts_with(dst) {
        return Err("cinema destination overlaps reviewed native reel".into());
    }
    let path = root.join("manifest.json");
    let stat = stamp(&fs::symlink_metadata(&path).map_err(io)?)?;
    let raw = read_metadata(&path, stat.0 as usize)?;
    if sha256_hex(&raw) != req.expected_manifest_sha256 {
        return Err("reviewed cinema reel manifest SHA256 mismatch".into());
    }
    let reel: NativeReel = serde_json::from_slice(&raw)
        .map_err(|e| format!("invalid reviewed cinema reel manifest: {e}"))?;
    let rf64 = match reel.container.as_str() {
        "RIFF" => false,
        "RF64" => true,
        _ => return Err("cinema sound source must be native RIFF or RF64 reel".into()),
    };
    if reel.schema != "kimo.native-production-bed-reel.1"
        || reel.encoding != Encoding::Pcm24
        || reel.sample_rate != RATE
        || reel.source_project_replayed
        || reel.routing_inferred
        || reel.loudness_certified
        || !(2..=MAX_CUES).contains(&reel.cues.len())
        || reel.outputs.len() != 3
    {
        return Err("cinema sound requires reviewed native PCM24 48 kHz reel v1".into());
    }
    let frames = reel.sample_frames;
    if frames == 0
        || !frames.is_multiple_of(EDIT_SAMPLES)
        || !reel.record_start_sample.is_multiple_of(EDIT_SAMPLES)
        || frames / EDIT_SAMPLES > MAX_UNITS
        || reel.record_start_sample.checked_add(frames) != Some(reel.record_end_exclusive)
        || reel
            .record_zero_bwf_time_reference
            .checked_add(reel.record_start_sample)
            != Some(reel.bwf_time_reference)
        || reel
            .bwf_time_reference
            .checked_add(frames)
            .is_none_or(|v| v > DAY)
        || frames
            .checked_mul(6)
            .is_none_or(|v| v > crate::guard::effective_limits().max_samples)
    {
        return Err("cinema sound needs exact whole 24fps edit units and frame-aligned record clock within bounded native sample/day budget".into());
    }
    let mut covered = 0u64;
    for (i, c) in reel.cues.iter().enumerate() {
        if c.cue_index != i
            || !matches!(
                c.manifest_schema.as_str(),
                "kimo.native-production-bed.1" | "kimo.native-production-bed.2"
            )
            || !digest(&c.expected_manifest_sha256)
            || c.reel_start_sample != covered
            || reel.record_start_sample.checked_add(covered) != Some(c.record_start_sample)
            || reel.bwf_time_reference.checked_add(covered) != Some(c.bwf_time_reference)
            || !(1..=MAX_COUNT).contains(&c.sample_frames)
            || c.record_start_sample.checked_add(c.sample_frames) != Some(c.record_end_exclusive)
            || c.outputs.len() != 3
            || !c.outputs.iter().zip(LAYOUTS).all(|(o, (name, _, _))| {
                o.layout == name && digest(&o.file_sha256) && digest(&o.data_sha256)
            })
        {
            return Err("reviewed cinema reel has contradictory contiguous cue lineage".into());
        }
        covered = covered
            .checked_add(c.sample_frames)
            .ok_or("cinema cue extent overflow")?;
    }
    if covered != frames {
        return Err("reviewed cinema reel cue lineage does not fill programme".into());
    }
    // Check the manifest's complete canonical layout descriptors, but only
    // the selected physical 5.1 member is read/hashed as source audio.
    let mut selected = None;
    for (i, ((name, names, mask), row)) in LAYOUTS.into_iter().zip(&reel.outputs).enumerate() {
        let r: ReelMember = serde_json::from_value(row.clone())
            .map_err(|e| format!("invalid cinema source member: {e}"))?;
        let n = data_size(frames, names.len(), Encoding::Pcm24)?;
        if r.layout != name
            || r.file != format!("{name}.wav")
            || r.data_bytes != n
            || r.file_bytes != n + head_len(Encoding::Pcm24, rf64)
            || row["container"] != json!(reel.container)
            || row["encoding"] != json!("pcm24")
            || row["sample_rate"] != json!(RATE)
            || row["sample_frames"] != json!(frames)
            || row["bwf_time_reference"] != json!(reel.bwf_time_reference)
            || row["channel_mask"] != json!(mask)
            || !row["speakers"].as_array().is_some_and(|v| {
                v.len() == names.len()
                    && v.iter()
                        .zip(names)
                        .all(|(s, n)| s["speaker"].as_str() == Some(*n))
            })
            || !digest(&r.file_sha256)
            || !digest(&r.data_sha256)
            || !digest(&r.header_sha256)
        {
            return Err(
                "reviewed cinema reel member contradicts native layout/clock/identity".into(),
            );
        }
        if i == 1 {
            selected = Some(r);
        }
    }
    Ok(ReviewedCinema {
        root,
        manifest_bytes: stat.0,
        reel,
        member: selected.unwrap(),
        rf64,
        units: frames / EDIT_SAMPLES,
    })
}
fn raw_stage(r: &ReviewedCinema, path: &Path) -> Result<(), String> {
    let source = r.root.join(&r.member.file);
    let (mut f, before) = open_reel(&source, r.member.file_bytes)?;
    let mut header = vec![0; head_len(Encoding::Pcm24, r.rf64) as usize];
    f.read_exact(&mut header).map_err(io)?;
    check_header(
        &header,
        1,
        r.reel.sample_frames,
        r.reel.bwf_time_reference,
        Encoding::Pcm24,
        r.rf64,
    )?;
    if sha256_hex(&header) != r.member.header_sha256 {
        return Err("actual cinema source BWF header SHA256 differs".into());
    }
    let mut out = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map_err(io)?;
    let mut full = Sha256::new();
    full.update(&header);
    let mut data = Sha256::new();
    let mut buf = vec![0; UNIT_BYTES as usize];
    for _ in 0..r.units {
        crate::guard::check();
        f.read_exact(&mut buf).map_err(io)?;
        full.update(&buf);
        data.update(&buf);
        out.write_all(&buf).map_err(io)?;
    }
    if f.read(&mut [0]).map_err(io)? != 0
        || !reel_unchanged(&f, &source, before)?
        || full.finish_hex() != r.member.file_sha256
        || data.finish_hex() != r.member.data_sha256
    {
        return Err("actual cinema source full/payload SHA256 or identity differs".into());
    }
    out.sync_all().map_err(io)?;
    Ok(())
}

struct Trusted {
    path: PathBuf,
    sha: String,
    bytes: u64,
}
fn trusted() -> Result<Trusted, String> {
    let path = std::env::var_os("KIMO_ASDCP_BRIDGE")
        .map(PathBuf::from)
        .ok_or("optional AS-DCP SDK bridge is not configured (KIMO_ASDCP_BRIDGE)")?;
    let sha = std::env::var("KIMO_ASDCP_BRIDGE_SHA256")
        .map_err(|_| "trusted AS-DCP bridge SHA256 is not configured")?;
    if !path.is_absolute() || !digest(&sha) {
        return Err(
            "AS-DCP bridge requires configured absolute executable and full reviewed SHA256".into(),
        );
    }
    let stat = stamp(&fs::symlink_metadata(&path).map_err(io)?)?;
    if stat.0 > 64 << 20 {
        return Err("trusted AS-DCP executable exceeds bounded 64 MiB".into());
    }
    Ok(Trusted {
        path,
        sha,
        bytes: stat.0,
    })
}
fn run_bridge(exe: &Path, op: &str, raw: &Path, mxf: &Path, units: u64) -> Result<Value, String> {
    let mut cmd = Process::new(exe);
    cmd.arg(op)
        .arg(raw)
        .arg(mxf)
        .arg(units.to_string())
        .stdin(Stdio::null())
        .env_clear();
    #[cfg(windows)]
    if let Some(v) = std::env::var_os("SystemRoot") {
        cmd.env("SystemRoot", v);
    }
    let bytes = crate::color::process::capture_strict(&mut cmd, 8192, Duration::from_secs(300))?;
    serde_json::from_slice(&bytes)
        .map_err(|e| format!("AS-DCP bridge returned invalid bounded JSON: {e}"))
}
fn checked_bridge(row: &Value, units: u64) -> Result<String, String> {
    let uuid = row["asset_uuid"]
        .as_str()
        .ok_or("AS-DCP bridge missing actual asset UUID")?;
    if uuid.len() != 32
        || uuid
            .bytes()
            .any(|b| !(b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
        || uuid.bytes().all(|b| b == b'0')
        || row["operation"] != json!("verify")
        || row["sdk_version"] != json!(SDK_VERSION)
        || row["edit_rate_num"] != 24
        || row["edit_rate_den"] != 1
        || row["audio_rate_num"] != 48000
        || row["audio_rate_den"] != 1
        || row["channels"] != 6
        || row["bits"] != 24
        || row["locked"] != 0
        || row["block_align"] != 18
        || row["avg_bps"] != 864000
        || row["edit_units"] != json!(units)
        || row["frame_bytes"] != json!(UNIT_BYTES)
        || row["channel_assignment_ul"] != json!(ASSIGNMENT)
        || row["label_set"] != "SMPTE"
        || row["encrypted"] != false
        || row["uses_hmac"] != false
        || row["all_indexed_words_verified"] != true
    {
        return Err(
            "actual AS-DCP SDK reopened sound descriptor/asset/indexed word verification differs"
                .into(),
        );
    }
    Ok(uuid.into())
}
fn ul(s: &str) -> [u8; 16] {
    let mut b = [0; 16];
    for (i, x) in b.iter_mut().enumerate() {
        *x = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap();
    }
    b
}
fn be16(b: &[u8]) -> u16 {
    u16::from_be_bytes(b[..2].try_into().unwrap())
}
fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes(b[..4].try_into().unwrap())
}
fn be64(b: &[u8]) -> u64 {
    u64::from_be_bytes(b[..8].try_into().unwrap())
}
fn local_set(b: &[u8]) -> Result<BTreeMap<u16, &[u8]>, String> {
    let mut at = 0;
    let mut fields = BTreeMap::new();
    while at < b.len() {
        if b.len() - at < 4 {
            return Err("actual MXF local-set tag truncated".into());
        }
        let tag = be16(&b[at..]);
        let n = be16(&b[at + 2..]) as usize;
        at += 4;
        let v = b
            .get(at..at + n)
            .ok_or("actual MXF local-set value extent invalid")?;
        if fields.insert(tag, v).is_some() {
            return Err("actual MXF duplicate local-set tag".into());
        }
        at += n;
    }
    Ok(fields)
}
fn value<'a>(fields: &BTreeMap<u16, &'a [u8]>, tag: u16, n: usize) -> Result<&'a [u8], String> {
    fields
        .get(&tag)
        .copied()
        .filter(|v| v.len() == n)
        .ok_or_else(|| format!("actual MXF missing/invalid local tag {tag:04x}"))
}
fn verify_primer(b: &[u8]) -> Result<(), String> {
    if b.len() < 8 {
        return Err("actual MXF primer truncated".into());
    }
    let count = be32(b) as usize;
    if count > 2048 || be32(&b[4..]) != 18 || b.len() != 8 + count * 18 {
        return Err("actual MXF primer extent differs".into());
    }
    let mut local = BTreeMap::new();
    let mut labels = BTreeSet::new();
    for row in b[8..].chunks_exact(18) {
        if local.insert(be16(row), &row[2..]).is_some() || !labels.insert(&row[2..]) {
            return Err("actual MXF duplicate primer binding".into());
        }
    }
    for (tag, label) in PRIMER_TAGS {
        if local.get(&tag).copied() != Some(ul(label).as_slice()) {
            return Err(format!(
                "actual MXF primer property mapping differs for {tag:04x}"
            ));
        }
    }
    Ok(())
}
fn verify_descriptor(b: &[u8], units: u64) -> Result<(), String> {
    let f = local_set(b)?;
    if be32(value(&f, 0x3001, 8)?) != 24
        || be32(&value(&f, 0x3001, 8)?[4..]) != 1
        || be64(value(&f, 0x3002, 8)?) != units
        || value(&f, 0x3004, 16)? != ul(WAVE_CONTAINER)
        || be32(value(&f, 0x3d03, 8)?) != 48000
        || be32(&value(&f, 0x3d03, 8)?[4..]) != 1
        || value(&f, 0x3d02, 1)? != [0]
        || be32(value(&f, 0x3d07, 4)?) != 6
        || be32(value(&f, 0x3d01, 4)?) != 24
        || be16(value(&f, 0x3d0a, 2)?) != 18
        || be32(value(&f, 0x3d09, 4)?) != 864000
        || value(&f, 0x3d32, 16)? != ul(ASSIGNMENT)
    {
        return Err("actual MXF WaveAudioDescriptor rate, duration, PCM layout or 5.1 ChannelAssignment differs".into());
    }
    Ok(())
}
fn verify_index(b: &[u8], units: u64) -> Result<(), String> {
    let f = local_set(b)?;
    if be32(value(&f, 0x3f0b, 8)?) != 24
        || be32(&value(&f, 0x3f0b, 8)?[4..]) != 1
        || be64(value(&f, 0x3f0c, 8)?) != 0
        || be64(value(&f, 0x3f0d, 8)?) != units
        || be32(value(&f, 0x3f05, 4)?) != 36020
        || be32(value(&f, 0x3f06, 4)?) != 129
        || be32(value(&f, 0x3f07, 4)?) != 1
        || value(&f, 0x3f08, 1)? != [0]
        || value(&f, 0x3f0e, 1)? != [0]
        || be32(value(&f, 0x3f0a, 8)?) != 0
    {
        return Err("actual MXF constant-byte edit unit index differs".into());
    }
    Ok(())
}
struct Partition {
    at: u64,
    end: u64,
    previous: u64,
    footer: u64,
    header_bytes: u64,
    index_bytes: u64,
    index_sid: u32,
    body_sid: u32,
}
fn part(b: &[u8], at: u64, end: u64) -> Result<Partition, String> {
    if b.len() != 120
        || be16(b) != 1
        || be16(&b[2..]) != 2
        || be32(&b[4..]) != 1
        || be64(&b[8..]) != at
        || be64(&b[52..]) != 0
        || &b[64..80] != ul(OP_ATOM)
        || be32(&b[80..]) != 2
        || be32(&b[84..]) != 16
        || &b[88..104] != ul(WAVE_CONTAINER)
        || &b[104..120] != ul(GENERIC_CONTAINER)
    {
        return Err("actual MXF SMPTE OP-Atom partition descriptor differs".into());
    }
    Ok(Partition {
        at,
        end,
        previous: be64(&b[16..]),
        footer: be64(&b[24..]),
        header_bytes: be64(&b[32..]),
        index_bytes: be64(&b[40..]),
        index_sid: be32(&b[48..]),
        body_sid: be32(&b[60..]),
    })
}
struct Scan {
    f: File,
    pos: u64,
    end: u64,
    full: Sha256,
}
impl Scan {
    fn read(&mut self, b: &mut [u8]) -> Result<(), String> {
        if self
            .pos
            .checked_add(b.len() as u64)
            .is_none_or(|v| v > self.end)
        {
            return Err("actual MXF KLV extent exceeds file".into());
        }
        self.f.read_exact(b).map_err(io)?;
        self.pos += b.len() as u64;
        self.full.update(b);
        Ok(())
    }
    fn small(&mut self, n: u64) -> Result<Vec<u8>, String> {
        if n > 1 << 20 {
            return Err("actual MXF metadata element exceeds bound".into());
        }
        let mut b = vec![0; n as usize];
        self.read(&mut b)?;
        Ok(b)
    }
    fn klv(&mut self) -> Result<([u8; 16], u64, usize), String> {
        let mut key = [0; 16];
        self.read(&mut key)?;
        if &key[..4] != [6, 14, 43, 52] {
            return Err("actual MXF KLV is not SMPTE UL".into());
        }
        let mut a = [0];
        self.read(&mut a)?;
        let bytes = if a[0] & 128 == 0 {
            0
        } else {
            (a[0] & 127) as usize
        };
        if bytes == 0 && a[0] & 128 != 0 || bytes > 8 {
            return Err("actual MXF unsupported BER length".into());
        }
        let n = if bytes == 0 {
            a[0] as u64
        } else {
            let mut b = [0; 8];
            self.read(&mut b[8 - bytes..])?;
            u64::from_be_bytes(b)
        };
        if self.pos.checked_add(n).is_none_or(|v| v > self.end) {
            return Err("actual MXF KLV value exceeds file".into());
        }
        Ok((key, n, 17 + bytes))
    }
}
struct MxfProof {
    bytes: u64,
    full_sha: String,
    pcm_sha: String,
    descriptor_sha: String,
    units: u64,
}
fn verify_mxf(
    path: &Path,
    units: u64,
    expected_pcm: &str,
    asset: &str,
) -> Result<MxfProof, String> {
    let data = units * UNIT_BYTES;
    let max = data
        .checked_add(units * 128)
        .and_then(|v| v.checked_add(2 << 20))
        .ok_or("cinema MXF extent bound overflow")?;
    let bytes = fs::symlink_metadata(path).map_err(io)?.len();
    if bytes <= data || bytes > max {
        return Err("actual cinema MXF byte extent outside bounded plaintext wrap".into());
    }
    let (f, before) = open_reel(path, bytes)?;
    let mut s = Scan {
        f,
        pos: 0,
        end: bytes,
        full: Sha256::new(),
    };
    let mut header = None;
    let mut body = None;
    let mut footer = None;
    let mut primer = false;
    let mut descriptor_sha = None;
    let mut source_uuid = false;
    let mut pcm = Sha256::new();
    let mut count = 0u64;
    let mut index = false;
    let mut rip = false;
    let mut klvs = 0;
    let keys = [
        HEADER,
        BODY,
        FOOTER,
        PRIMER,
        WAVE_DESC,
        SOURCE_PACKAGE,
        INDEX,
        RIP,
        PCM_KEY,
        FILL,
    ]
    .map(ul);
    while s.pos < s.end {
        crate::guard::check();
        klvs += 1;
        if klvs > units + 4096 || rip {
            return Err("actual MXF KLV count/terminal RIP extent differs".into());
        }
        let at = s.pos;
        let (key, n, prefix) = s.klv()?;
        let end = s.pos + n;
        if key == keys[0] && at == 0 && header.is_none() {
            let p = part(&s.small(n)?, at, end)?;
            if p.previous != 0 || p.index_bytes != 0 || p.index_sid != 0 || p.body_sid != 0 {
                return Err("actual MXF header partition links differ".into());
            }
            header = Some(p);
        } else if key == keys[1]
            && header.is_some()
            && body.is_none()
            && primer
            && descriptor_sha.is_some()
            && source_uuid
        {
            let p = part(&s.small(n)?, at, end)?;
            let h = header.as_ref().unwrap();
            if p.previous != h.at
                || p.footer != 0
                || p.header_bytes != 0
                || p.index_bytes != 0
                || p.index_sid != 0
                || p.body_sid != 1
                || at != h.end + h.header_bytes
            {
                return Err("actual MXF body partition links differ".into());
            }
            body = Some(p);
        } else if key == keys[2] && body.is_some() && footer.is_none() && count == units {
            let p = part(&s.small(n)?, at, end)?;
            if p.previous != body.as_ref().unwrap().at
                || p.footer != at
                || header.as_ref().unwrap().footer != at
                || p.header_bytes != 0
                || p.index_sid != 129
                || p.body_sid != 0
            {
                return Err("actual MXF footer partition links differ".into());
            }
            footer = Some(p);
        } else if key == keys[3] && header.is_some() && body.is_none() && !primer {
            verify_primer(&s.small(n)?)?;
            primer = true;
        } else if key == keys[4] && primer && body.is_none() && descriptor_sha.is_none() {
            let b = s.small(n)?;
            verify_descriptor(&b, units)?;
            descriptor_sha = Some(sha256_hex(&b));
        } else if key == keys[5] && primer && body.is_none() && !source_uuid {
            let b = s.small(n)?;
            let fields = local_set(&b)?;
            let umid = value(&fields, 0x4401, 32)?;
            if umid[16..] != ul(asset) {
                return Err("actual MXF source-package UMID asset UUID differs".into());
            }
            source_uuid = true;
        } else if key == keys[8] && body.is_some() && footer.is_none() {
            if n != UNIT_BYTES || prefix != 20 || count >= units {
                return Err("actual MXF PCM edit unit has short/long or extra frame".into());
            }
            let mut b = vec![0; UNIT_BYTES as usize];
            s.read(&mut b)?;
            pcm.update(&b);
            count += 1;
        } else if key == keys[6] && footer.is_some() && !index {
            let p = footer.as_ref().unwrap();
            if at != p.end || end - at != p.index_bytes {
                return Err("actual MXF footer index extent differs".into());
            }
            verify_index(&s.small(n)?, units)?;
            index = true;
        } else if key == keys[7] && index && !rip {
            let b = s.small(n)?;
            if b.len() != 40
                || be32(&b) != 0
                || be64(&b[4..]) != header.as_ref().unwrap().at
                || be32(&b[12..]) != 1
                || be64(&b[16..]) != body.as_ref().unwrap().at
                || be32(&b[24..]) != 0
                || be64(&b[28..]) != footer.as_ref().unwrap().at
                || be32(&b[36..]) as u64 != end - at
                || end != bytes
            {
                return Err("actual MXF random index pack positions differ".into());
            }
            rip = true;
        } else if primer
            && body.is_none()
            && (key == keys[9] || key[..12] == [6, 14, 43, 52, 2, 83, 1, 1, 13, 1, 1, 1])
        {
            // Other bounded header local sets or filler stay in the full
            // digest. No unknown/extra body essence or trailing bytes.
            if keys.contains(&key) && key != keys[9] {
                return Err("actual MXF duplicate or out-of-order structural KLV".into());
            }
            let _ = s.small(n)?;
        } else {
            return Err("unsupported or out-of-order actual cinema MXF KLV".into());
        }
        if s.pos != end {
            return Err("actual MXF KLV extent did not match read".into());
        }
    }
    let pcm_sha = pcm.finish_hex();
    if !rip
        || !index
        || count != units
        || pcm_sha != expected_pcm
        || s.f.read(&mut [0]).map_err(io)? != 0
        || !reel_unchanged(&s.f, path, before)?
    {
        return Err(
            "actual MXF complete indexed physical PCM payload or file identity differs".into(),
        );
    }
    Ok(MxfProof {
        bytes,
        full_sha: s.full.finish_hex(),
        pcm_sha,
        descriptor_sha: descriptor_sha.ok_or("missing actual MXF descriptor")?,
        units: count,
    })
}
fn run(_s: &mut Session, a: &Value) -> Result<Value, String> {
    let req: CinemaRequest = serde_json::from_value(a.clone())
        .map_err(|e| format!("invalid cinema sound request: {e}"))?;
    if !(32..=8192).contains(&req.max_work_mib) {
        return Err("cinema max_work_mib must be 32..8192".into());
    }
    let dst = publish::destination(&req.dest_dir)?;
    let r = reviewed(&req, &dst)?;
    let sdk = trusted()?;
    let budget = r
        .member
        .data_bytes
        .checked_mul(2)
        .and_then(|v| v.checked_add(r.units * 128 + sdk.bytes + (4 << 20)))
        .ok_or("cinema work byte extent overflow")?;
    if budget > req.max_work_mib * 1024 * 1024 {
        return Err("cinema sound wrap exceeds explicit max_work_mib bound".into());
    }
    let mut stage = Stage::new(dst.parent().ok_or("cinema destination parent missing")?)?;
    let exe = stage.0.join(if cfg!(windows) {
        "bridge.exe"
    } else {
        "bridge"
    });
    copy_hash(&sdk.path, Some(&exe), &sdk.sha, Some(sdk.bytes))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).map_err(io)?;
    }
    let raw = stage.0.join("source.pcm");
    raw_stage(&r, &raw)?;
    hash_reel(&raw, r.member.data_bytes, &r.member.data_sha256)?;
    let mxf = stage.0.join("sound.mxf");
    let wrapped = run_bridge(&exe, "wrap", &raw, &mxf, r.units)?;
    if wrapped["operation"] != "wrap"
        || wrapped["sdk_version"] != SDK_VERSION
        || wrapped["edit_units"] != json!(r.units)
    {
        return Err("AS-DCP bridge wrap did not return expected bounded result".into());
    }
    copy_hash(&exe, None, &sdk.sha, Some(sdk.bytes))?;
    let verified = run_bridge(&exe, "verify", &raw, &mxf, r.units)?;
    let asset = checked_bridge(&verified, r.units)?;
    let proof = verify_mxf(&mxf, r.units, &r.member.data_sha256, &asset)?;
    hash_reel(&raw, r.member.data_bytes, &r.member.data_sha256)?;
    copy_hash(&exe, None, &sdk.sha, Some(sdk.bytes))?;
    fs::remove_file(&raw).map_err(io)?;
    fs::remove_file(&exe).map_err(io)?;
    let mut manifest = json!({"schema":"kimo.native-cinema-sound-track.1","file":"sound.mxf","file_bytes":proof.bytes,"file_sha256":proof.full_sha,
        "data_sha256":proof.pcm_sha,"data_bytes":r.member.data_bytes,"wave_audio_descriptor_sha256":proof.descriptor_sha,
        "asset_uuid":asset,"edit_units":proof.units,"edit_rate":[24,1],"sample_rate":RATE,"samples_per_edit_unit":EDIT_SAMPLES,
        "bytes_per_edit_unit":UNIT_BYTES,"sample_frames":r.reel.sample_frames,"encoding":"pcm24","layout":"surround51",
        "speaker_order":["FL","FR","FC","LFE","SL","SR"],"channel_assignment_ul":ASSIGNMENT,"operational_pattern_ul":OP_ATOM});
    let lineage = json!({"record_start_sample":r.reel.record_start_sample,"record_end_exclusive":r.reel.record_end_exclusive,
        "record_zero_bwf_time_reference":r.reel.record_zero_bwf_time_reference,"bwf_time_reference":r.reel.bwf_time_reference,
        "record_start_edit_unit":r.reel.record_start_sample/EDIT_SAMPLES,"bwf_clock_preserved_in_sidecar":true,
        "reviewed_reel_manifest_sha256":req.expected_manifest_sha256,"selected_source_file":r.member.file,
        "selected_source_file_sha256":r.member.file_sha256,"selected_source_header_sha256":r.member.header_sha256,
        "selected_source_data_sha256":r.member.data_sha256,"source_scope":"selected actual 5.1 member; other layout descriptors only"});
    let verification = json!({"sdk":"CineCert asdcplib","sdk_version":SDK_VERSION,"sdk_source_commit":SDK_COMMIT,"trusted_bridge_sha256":sdk.sha,"sdk_reopened_descriptor":verified,
        "native_klv_index_descriptor_verified":true,"source_pcm_untouched":true,"encrypted":false,"uses_hmac":false,
        "full_dcp_package":false,"dci_certified":false,"loudness_certified":false});
    let target = manifest.as_object_mut().unwrap();
    target.extend(lineage.as_object().unwrap().clone());
    target.extend(verification.as_object().unwrap().clone());
    let bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    let sha = write_exact(&stage.0.join("manifest.json"), &bytes)?;
    hash_reel(&mxf, proof.bytes, &proof.full_sha)?;
    copy_hash(
        &stage.0.join("manifest.json"),
        None,
        &sha,
        Some(bytes.len() as u64),
    )?;
    hash_reel(
        &r.root.join(&r.member.file),
        r.member.file_bytes,
        &r.member.file_sha256,
    )?;
    copy_hash(
        &r.root.join("manifest.json"),
        None,
        &req.expected_manifest_sha256,
        Some(r.manifest_bytes),
    )?;
    if directory(&req.directory)? != r.root {
        return Err("reviewed cinema reel directory changed before publication".into());
    }
    copy_hash(&sdk.path, None, &sdk.sha, Some(sdk.bytes))?;
    publish::sync_dir(&stage.0)?;
    crate::guard::check();
    publish::publish(&stage.0, &dst)?;
    stage.1 = true;
    Ok(crate::buildinfo::stamp(
        json!({"directory":dst,"file":dst.join("sound.mxf"),"manifest":dst.join("manifest.json"),"manifest_sha256":sha,
        "file_sha256":proof.full_sha,"data_sha256":proof.pcm_sha,"asset_uuid":asset,"edit_units":proof.units,"sample_frames":r.reel.sample_frames,
        "bridge_sha256":sdk.sha,"sdk_reopened_verified":true,"native_klv_index_descriptor_verified":true,"source_reverified":true,"project_changed":false,
        "source_pcm_untouched":true,"dci_certified":false,"full_dcp_package":false}),
    ))
}
pub(super) fn command() -> Command {
    let mut schema = obj(
        vec![
            ("directory", s("reviewed native PCM24 reel directory")),
            (
                "expected_manifest_sha256",
                json!({"type":"string","pattern":"^[a-f0-9]{64}$"}),
            ),
            (
                "dest_dir",
                s("new absolute cinema sound-track package directory"),
            ),
            (
                "max_work_mib",
                json!({"type":"integer","minimum":32,"maximum":8192,"default":1024}),
            ),
        ],
        &["directory", "expected_manifest_sha256", "dest_dir"],
    );
    schema["additionalProperties"] = json!(false);
    Command {
        name: "export_verified_cinema_sound_track",
        description: "Wrap a reviewed native 5.1 PCM24 cinema sound reel as an actual SMPTE AS-DCP MXF sound track. Unencrypted OP-Atom at exact 24fps, 48k (2000 samples per edit unit), fixed valid 5.1(side) Configuration 1 channel assignment. Optional locally built trusted pinned CineCert SDK bridge, no automatic binary downloads. SDK reopens actual descriptor/index and compares each PCM edit unit; independent native KLV/primer/partition/RIP/index/UMID/physical PCM verification plus live source and output hashes before atomic create-only publication. Exact record/BWF origin lineage in sidecar. No DCP package, encryption, KDM, loudness or cinema certification.",
        mutates: false,
        schema,
        run,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_official_asdcp_fixture_and_corrupt_wire_refusals() {
        // Independently generated by official unmodified asdcp-wrap 2.13.2
        // from two edit units of original technical signals (see fixture JSON).
        let raw = include_bytes!("../../../../../tests/data/foreign_cinema_sound_fixture.mxf");
        let expected = "a55ed12cb38c9ccbf4bc855b5bd753d185b66ba7af302f143ac8f37acc9e16ef";
        let asset = "34803d0b2ae44ab390fe6f630bd1e04a";
        let stage = Stage::new(&std::env::temp_dir()).unwrap();
        let path = stage.0.join("official.mxf");
        fs::write(&path, raw).unwrap();
        let valid = verify_mxf(&path, 2, expected, asset).unwrap();
        assert_eq!(
            valid.full_sha,
            "6b53bda21e8b957a21baa6d5dd716bcdb442aef9a9bb65500de1499106e8668e"
        );
        assert_eq!(valid.pcm_sha, expected);
        assert_eq!(valid.units, 2);
        assert!(verify_mxf(&path, 2, &"0".repeat(64), asset).is_err());
        assert!(verify_mxf(&path, 2, expected, "14803d0b2ae44ab390fe6f630bd1e04a").is_err());
        let locate = |pattern: &[u8]| {
            raw.windows(pattern.len())
                .position(|b| b == pattern)
                .unwrap()
        };
        let essence = locate(&ul(PCM_KEY));
        let descriptor = locate(&ul(ASSIGNMENT));
        let primer = locate(&ul(PRIMER_TAGS[8].1));
        let index = locate(&[0x3f, 0x0d, 0, 8, 0, 0, 0, 0, 0, 0, 0, 2]);
        let corrupt = [
            (essence + 19, raw[essence + 19] - 1),       // short edit unit
            (essence + 19, raw[essence + 19] + 1),       // long edit unit
            (essence + 20, raw[essence + 20] ^ 1),       // physical PCM difference
            (descriptor + 15, raw[descriptor + 15] ^ 1), // assignment UL
            (primer + 15, raw[primer + 15] ^ 1),         // primer property mapping
            (index + 11, 3),                             // contradictory duration
            (20 + 31, raw[20 + 31] ^ 1),                 // actual header footer position
        ];
        for (at, value) in corrupt {
            let mut bad = raw.to_vec();
            bad[at] = value;
            fs::write(&path, &bad).unwrap();
            assert!(
                verify_mxf(&path, 2, expected, asset).is_err(),
                "corrupt wire byte {at} accepted"
            );
        }
        fs::write(&path, &raw[..raw.len() - 1]).unwrap();
        assert!(verify_mxf(&path, 2, expected, asset).is_err());
        let mut bad = raw.to_vec();
        bad.push(0);
        fs::write(&path, bad).unwrap();
        assert!(verify_mxf(&path, 2, expected, asset).is_err());
    }

    #[test]
    fn native_cinema_local_sets_require_exact_actual_tags() {
        let fields = [
            (0x3001, vec![0, 0, 0, 24, 0, 0, 0, 1]),
            (0x3002, 2u64.to_be_bytes().to_vec()),
            (0x3004, ul(WAVE_CONTAINER).to_vec()),
            (0x3d03, vec![0, 0, 187, 128, 0, 0, 0, 1]),
            (0x3d02, vec![0]),
            (0x3d07, 6u32.to_be_bytes().to_vec()),
            (0x3d01, 24u32.to_be_bytes().to_vec()),
            (0x3d0a, 18u16.to_be_bytes().to_vec()),
            (0x3d09, 864000u32.to_be_bytes().to_vec()),
            (0x3d32, ul(ASSIGNMENT).to_vec()),
        ];
        let mut b = vec![];
        for (tag, v) in fields {
            b.extend((tag as u16).to_be_bytes());
            b.extend((v.len() as u16).to_be_bytes());
            b.extend(v);
        }
        assert!(verify_descriptor(&b, 2).is_ok());
        assert!(verify_descriptor(&b, 3).is_err());
        let last = b.len() - 1;
        b[last] ^= 1;
        assert!(verify_descriptor(&b, 2).is_err());
        assert!(verify_descriptor(&b[..b.len() - 1], 2).is_err());
    }
}
