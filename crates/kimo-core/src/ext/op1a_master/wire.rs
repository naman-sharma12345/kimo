//! Strict physical profile for our CBC/VC-3+BMX OP1a writer. No generic
//! untrusted foreign MXF parsing, probing or import.
use super::*;
use std::collections::BTreeMap;
const OP: &str = "060e2b34040101010d01020101010900";
const VC3_EC: &str = "060e2b340401010a0d01030102110100";
const PCM_EC: &str = "060e2b34040101010d01030102060100";
const GENERIC: &str = "060e2b34040101030d010301027f0100";
const HEADER: &str = "060e2b34020501010d01020101020400";
const BODY: &str = "060e2b34020501010d01020101030400";
const FOOTER: &str = "060e2b34020501010d01020101040400";
const PRIMER: &str = "060e2b34020501010d01020101050100";
const RIP: &str = "060e2b34020501010d01020101110100";
const FILL: &str = "060e2b34010101020301021001000000";
const INDEX: &str = "060e2b34025301010d01020101100100";
const CDCI: &str = "060e2b34025301010d01010101012800";
const WAVE: &str = "060e2b34025301010d01010101014800";
const TC: &str = "060e2b34025301010d01010101011400";
const PIC: &str = "060e2b34010201010d01030115010c00";
const LEFT: &str = "060e2b34010201010d01030116020100";
const RIGHT: &str = "060e2b34010201010d01030116020101";
pub(crate) const EDIT: usize = VC3 + 2 * MONO + 60;
const PCM_GUID: [u8; 16] = [
    1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
];

fn u16l(b: &[u8]) -> u16 {
    u16::from_le_bytes(b[..2].try_into().unwrap())
}
fn u32l(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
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
fn ul(s: &str) -> [u8; 16] {
    std::array::from_fn(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap())
}
fn is(k: &[u8], v: &str) -> bool {
    k == ul(v)
}
fn hex(v: &[u8]) -> String {
    v.iter().map(|b| format!("{b:02x}")).collect()
}
pub(super) fn check_vc3(b: &[u8]) -> Result<(), String> {
    if b.len() != VC3
        || !b.starts_with(&[0, 0, 2, 0x80, 1])
        || b[5] & 3 != 1
        || be16(&b[24..]) != 1080
        || be16(&b[26..]) != 1920
        || b[33] >> 5 != 2
        || be32(&b[40..]) != 1235
    {
        return Err(
            "OP1a actual native VC-3 coding unit is not fixed CID1235 progressive 1920x1080 10-bit"
                .into(),
        );
    }
    Ok(())
}
pub(super) struct Audio {
    pub data: Vec<u8>,
    pub left: Vec<u8>,
    pub right: Vec<u8>,
}
fn list_info(b: &[u8]) -> Result<(), String> {
    if b.len() < 4 || &b[..4] != b"INFO" {
        return Err("OP1a WAV only permits bounded non-semantic INFO software metadata; no hidden recording metadata".into());
    }
    let mut i = 4;
    let mut seen = false;
    while i < b.len() {
        if i + 8 > b.len() {
            return Err("OP1a truncated INFO chunk".into());
        }
        let id = &b[i..i + 4];
        let n = u32l(&b[i + 4..]) as usize;
        i += 8;
        let end = i.checked_add(n).ok_or("OP1a INFO extent overflow")?;
        if id != b"ISFT"
            || seen
            || n == 0
            || n > 256
            || end > b.len()
            || b[end - 1] != 0
            || !b[i..end - 1].iter().all(|v| (32..=126).contains(v))
        {
            return Err(
                "OP1a WAV non-software INFO metadata outside reviewed detached audio print".into(),
            );
        }
        seen = true;
        i = end + (n & 1);
        if i > b.len() || n % 2 == 1 && b[end] != 0 {
            return Err("OP1a INFO padding invalid".into());
        }
    }
    Ok(())
}
pub(super) fn audio(b: &[u8], count: u64) -> Result<Audio, String> {
    if b.len() < 44
        || &b[..4] != b"RIFF"
        || &b[8..12] != b"WAVE"
        || u32l(&b[4..]) as usize + 8 != b.len()
    {
        return Err("OP1a requires exact complete bounded RIFF/WAVE PCM24 print, not RF64 or truncated audio".into());
    }
    let mut i = 12;
    let (mut fmt, mut data, mut info) = (None, None, false);
    while i < b.len() {
        if i + 8 > b.len() {
            return Err("OP1a WAVE chunk header truncated".into());
        }
        let id = &b[i..i + 4];
        let n = u32l(&b[i + 4..]) as usize;
        i += 8;
        let end = i
            .checked_add(n)
            .filter(|o| *o <= b.len())
            .ok_or("OP1a WAVE chunk extent outside complete reviewed file")?;
        let v = &b[i..end];
        match id{
            b"fmt " if fmt.is_none()&&data.is_none()=>fmt=Some(v),
            b"LIST" if !info&&data.is_none()&&n<=1024=>{list_info(v)?;info=true;},
            b"data" if fmt.is_some()&&data.is_none()=>data=Some(v),
            _=>return Err("OP1a audio print refuses BWF time-reference, iXML, alternate chunks or duplicate metadata; do not silently discard acquisition timing".into())
        }
        i = end + (n & 1);
        if i > b.len() || n % 2 == 1 && b[end] != 0 {
            return Err("OP1a WAVE padding invalid".into());
        }
    }
    let f = fmt.ok_or("OP1a WAV fmt missing")?;
    if !matches!(f.len(), 16 | 18 | 40)
        || u16l(&f[2..]) != 2
        || u32l(&f[4..]) != 48000
        || u32l(&f[8..]) != 288000
        || u16l(&f[12..]) != 6
        || u16l(&f[14..]) != 24
    {
        return Err(
            "OP1a audio requires native 48k stereo integer PCM24 exact six-byte interleave".into(),
        );
    }
    let tag = u16l(f);
    if !(tag == 1 && (f.len() == 16 || f.len() == 18 && u16l(&f[16..]) == 0)
        || tag == 0xfffe
            && f.len() == 40
            && u16l(&f[16..]) == 22
            && u16l(&f[18..]) == 24
            && u32l(&f[20..]) == 3
            && f[24..] == PCM_GUID)
    {
        return Err(
            "OP1a PCM24 WAVE encoding/speaker mask differs from reviewed exact FL/FR order".into(),
        );
    }
    let v = data.ok_or("OP1a complete WAVE data missing")?;
    if v.len() as u64 != count * AUDIO_FRAME as u64 * 6 {
        return Err("OP1a exact 1920 stereo PCM24 samples per 25fps picture unit required; no truncate, pad or shortest".into());
    }
    crate::resource_limits::reserve(v.len() * 2)?;
    let mut left = Vec::with_capacity(v.len() / 2);
    let mut right = Vec::with_capacity(v.len() / 2);
    for f in v.chunks_exact(6) {
        left.extend_from_slice(&f[..3]);
        right.extend_from_slice(&f[3..]);
    }
    Ok(Audio {
        data: v.to_vec(),
        left,
        right,
    })
}
pub(super) fn canonical_wav(a: &Audio) -> Vec<u8> {
    let n = a.data.len() as u32;
    let mut b = Vec::with_capacity(a.data.len() + 44);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(n + 36).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    for v in [1u16, 2] {
        b.extend_from_slice(&v.to_le_bytes())
    }
    for v in [48000u32, 288000] {
        b.extend_from_slice(&v.to_le_bytes())
    }
    for v in [6u16, 24] {
        b.extend_from_slice(&v.to_le_bytes())
    }
    b.extend_from_slice(b"data");
    b.extend_from_slice(&n.to_le_bytes());
    b.extend_from_slice(&a.data);
    b
}

struct Klv {
    key: [u8; 16],
    value: Vec<u8>,
    at: u64,
}
struct Scan {
    file: File,
    len: u64,
    pos: u64,
    hash: Sha256,
}
impl Scan {
    fn open(path: &Path, max: u64) -> Result<Self, String> {
        let m = stamp(&fs::symlink_metadata(path).map_err(io)?)?;
        if m.bytes == 0 || m.bytes > max {
            return Err("OP1a native MXF file size exceeds bounded profile".into());
        }
        let file = open_regular(path)?;
        if stamp(&file.metadata().map_err(io)?)? != m {
            return Err("OP1a physical MXF changed during open".into());
        }
        Ok(Self {
            file,
            len: m.bytes,
            pos: 0,
            hash: Sha256::new(),
        })
    }
    fn get(&mut self, b: &mut [u8]) -> Result<(), String> {
        self.pos = self
            .pos
            .checked_add(b.len() as u64)
            .filter(|v| *v <= self.len)
            .ok_or("OP1a KLV crosses complete file extent")?;
        self.file.read_exact(b).map_err(io)?;
        self.hash.update(b);
        Ok(())
    }
    fn next(&mut self) -> Result<Klv, String> {
        crate::guard::check();
        let at = self.pos;
        let mut k = [0u8; 20];
        self.get(&mut k)?;
        if k[16] != 0x83 {
            return Err(
                "OP1a physical strict BMX frame-wrapped profile requires fixed 4-byte BER length"
                    .into(),
            );
        }
        let len = ((k[17] as usize) << 16) | ((k[18] as usize) << 8) | k[19] as usize;
        if len > 1 << 20 || len as u64 > self.len - self.pos {
            return Err("OP1a physical KLV value exceeds bounded size/extent".into());
        }
        let mut value = vec![0u8; len];
        self.get(&mut value)?;
        Ok(Klv {
            key: k[..16].try_into().unwrap(),
            value,
            at,
        })
    }
}
struct Part {
    footer: u64,
    header: u64,
    index: u64,
    index_sid: u32,
    body_offset: u64,
    body_sid: u32,
}
fn part(k: &Klv, key: &str, prev: u64, footer: Option<u64>) -> Result<Part, String> {
    let b = &k.value;
    if !is(&k.key, key)
        || b.len() != 136
        || be16(b) != 1
        || be16(&b[2..]) != 3
        || be32(&b[4..]) != 1
        || be64(&b[8..]) != k.at
        || be64(&b[16..]) != prev
        || footer.is_some_and(|v| v != be64(&b[24..]))
        || !is(&b[64..80], OP)
        || be32(&b[80..]) != 3
        || be32(&b[84..]) != 16
        || !is(&b[88..104], PCM_EC)
        || !is(&b[104..120], GENERIC)
        || !is(&b[120..136], VC3_EC)
    {
        return Err("OP1a physical closed-complete partition chain/operational pattern/essence container labels differ".into());
    }
    Ok(Part {
        footer: be64(&b[24..]),
        header: be64(&b[32..]),
        index: be64(&b[40..]),
        index_sid: be32(&b[48..]),
        body_offset: be64(&b[52..]),
        body_sid: be32(&b[60..]),
    })
}
type Local<'a> = BTreeMap<u16, &'a [u8]>;
fn local(b: &[u8]) -> Result<Local<'_>, String> {
    let mut m = Local::new();
    let mut i = 0;
    while i < b.len() {
        if i + 4 > b.len() {
            return Err("OP1a local set truncated header".into());
        }
        let tag = be16(&b[i..]);
        let n = be16(&b[i + 2..]) as usize;
        i += 4;
        let end = i
            .checked_add(n)
            .filter(|j| *j <= b.len())
            .ok_or("OP1a local item crosses set")?;
        if m.insert(tag, &b[i..end]).is_some() {
            return Err("OP1a duplicate local metadata tag".into());
        }
        i = end;
    }
    Ok(m)
}
fn item<'a>(m: &Local<'a>, tag: u16, len: usize) -> Result<&'a [u8], String> {
    m.get(&tag)
        .copied()
        .filter(|v| v.len() == len)
        .ok_or_else(|| format!("OP1a required physical tag {tag:04x} size differs"))
}
fn n(m: &Local, tag: u16, len: usize, val: u64) -> Result<(), String> {
    let v = item(m, tag, len)?;
    if v.iter().fold(0u64, |a, b| (a << 8) | u64::from(*b)) != val {
        return Err(format!(
            "OP1a physical numeric descriptor/index tag {tag:04x} differs"
        ));
    }
    Ok(())
}
fn label(m: &Local, tag: u16, want: &str) -> Result<(), String> {
    if !is(item(m, tag, 16)?, want) {
        return Err(format!("OP1a physical descriptor UL tag {tag:04x} differs"));
    }
    Ok(())
}
fn primer(k: &Klv) -> Result<(), String> {
    let b = &k.value;
    if !is(&k.key, PRIMER)
        || b.len() < 8
        || be32(&b[4..]) != 18
        || be32(b) as usize * 18 + 8 != b.len()
    {
        return Err("OP1a invalid physical primer".into());
    }
    let mut p = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for r in b[8..].chunks_exact(18) {
        let val: [u8; 16] = r[2..].try_into().unwrap();
        if p.insert(be16(r), val).is_some() || !seen.insert(val) {
            return Err("OP1a duplicate primer tag/UL".into());
        }
    }
    // Verify every interpreted header local tag against the actual ST377
    // property UL, not just the numeric local tag chosen by a writer.
    for (tag, want) in [
        (0x0201, "060e2b34010101020407010000000000"),
        (0x0202, "060e2b34010101020702020101030000"),
        (0x1501, "060e2b34010101020702010301050000"),
        (0x1502, "060e2b34010101020404010102060000"),
        (0x1503, "060e2b34010101010404010105000000"),
        (0x3001, "060e2b34010101010406010100000000"),
        (0x3002, "060e2b34010101010406010200000000"),
        (0x3004, "060e2b34010101020601010401020000"),
        (0x3006, "060e2b34010101050601010305000000"),
        (0x3201, "060e2b34010101020401060100000000"),
        (0x3202, "060e2b34010101010401050201000000"),
        (0x3203, "060e2b34010101010401050202000000"),
        (0x3204, "060e2b34010101010401050107000000"),
        (0x3205, "060e2b34010101010401050108000000"),
        (0x3208, "060e2b3401010101040105010b000000"),
        (0x3209, "060e2b3401010101040105010c000000"),
        (0x320c, "060e2b34010101010401030104000000"),
        (0x320e, "060e2b34010101010401010101000000"),
        (0x3210, "060e2b34010101020401020101010200"),
        (0x3215, "060e2b34010101050405011300000000"),
        (0x3219, "060e2b34010101090401020101060100"),
        (0x321a, "060e2b34010101020401020101030100"),
        (0x3301, "060e2b3401010102040105030a000000"),
        (0x3302, "060e2b34010101010401050105000000"),
        (0x3303, "060e2b34010101010401050106000000"),
        (0x3304, "060e2b34010101010401050303000000"),
        (0x3305, "060e2b34010101010401050304000000"),
        (0x3306, "060e2b34010101020401050305000000"),
        (0x3308, "060e2b34010101020401050110000000"),
        (0x3d01, "060e2b34010101040402030304000000"),
        (0x3d03, "060e2b34010101050402030101010000"),
        (0x3d07, "060e2b34010101050402010104000000"),
        (0x3d09, "060e2b34010101050402030305000000"),
        (0x3d0a, "060e2b34010101050402030201000000"),
        (0x3c0a, "060e2b34010101010101150200000000"),
    ] {
        if p.get(&tag) != Some(&ul(want)) {
            return Err(format!(
                "OP1a primer physical property mapping {tag:04x} differs"
            ));
        }
    }
    Ok(())
}
fn descriptor(k: &Klv, count: u64, tc: u64) -> Result<Option<u32>, String> {
    let m = local(&k.value)?;
    if item(&m, 0x3c0a, 16)?.iter().all(|b| *b == 0) {
        return Err("OP1a invalid physical descriptor UID".into());
    }
    if is(&k.key, CDCI) {
        for (t, l, v) in [
            (0x3001, 8, 25u64 << 32 | 1),
            (0x3002, 8, count),
            (0x3006, 4, 1001),
            (0x3202, 4, 1080),
            (0x3203, 4, 1920),
            (0x3204, 4, 1080),
            (0x3205, 4, 1920),
            (0x3208, 4, 1080),
            (0x3209, 4, 1920),
            (0x320c, 1, 0),
            (0x320e, 8, 16u64 << 32 | 9),
            (0x3215, 1, 4),
            (0x3301, 4, 10),
            (0x3302, 4, 2),
            (0x3303, 1, 4),
            (0x3304, 4, 64),
            (0x3305, 4, 940),
            (0x3306, 4, 897),
            (0x3308, 4, 1),
        ] {
            n(&m, t, l, v)?
        }
        for (t, v) in [
            (0x3004, VC3_EC),
            (0x3201, "060e2b340401010a0401020271010000"),
            (0x3210, "060e2b34040101010401010101020000"),
            (0x321a, "060e2b34040101010401010102020000"),
            (0x3219, "060e2b34040101060401010103030000"),
        ] {
            label(&m, t, v)?
        }
        Ok(Some(1001))
    } else if is(&k.key, WAVE) {
        for (t, l, v) in [
            (0x3001, 8, 25u64 << 32 | 1),
            (0x3002, 8, count),
            (0x3d03, 8, 48000u64 << 32 | 1),
            (0x3d07, 4, 1),
            (0x3d01, 4, 24),
            (0x3d0a, 2, 3),
            (0x3d09, 4, 144000),
        ] {
            n(&m, t, l, v)?
        }
        label(&m, 0x3004, PCM_EC)?;
        let id = be32(item(&m, 0x3006, 4)?);
        if !matches!(id, 2001 | 2002) {
            return Err("OP1a physical audio descriptor track association differs".into());
        }
        Ok(Some(id))
    } else if is(&k.key, TC) {
        n(&m, 0x0202, 8, count)?;
        n(&m, 0x1501, 8, tc)?;
        n(&m, 0x1502, 2, 25)?;
        n(&m, 0x1503, 1, 0)?;
        label(&m, 0x0201, "060e2b34040101010103020101000000")?;
        Ok(None)
    } else {
        Err("OP1a unexpected physical descriptor".into())
    }
}
fn cbe(k: &Klv, count: u64) -> Result<(), String> {
    if !is(&k.key, INDEX) {
        return Err("OP1a physical constant-byte index missing".into());
    }
    let m = local(&k.value)?;
    if m.len() != 8 || item(&m, 0x3c0a, 16)?.iter().all(|b| *b == 0) {
        return Err("OP1a physical CBE index field inventory differs".into());
    }
    for (t, l, v) in [
        (0x3f0b, 8, 25u64 << 32 | 1),
        (0x3f0c, 8, 0),
        (0x3f0d, 8, count),
        (0x3f05, 4, EDIT as u64),
        (0x3f06, 4, 1),
        (0x3f07, 4, 2),
    ] {
        n(&m, t, l, v)?
    }
    let delta = item(&m, 0x3f09, 26)?;
    if be32(delta) != 3 || be32(&delta[4..]) != 6 {
        return Err("OP1a physical CBE delta entry shape differs".into());
    }
    for (i, offset) in [0, VC3 + 20, VC3 + MONO + 40].into_iter().enumerate() {
        let a = &delta[8 + 6 * i..];
        if a[..2] != [0, 0] || be32(&a[2..]) as usize != offset {
            return Err("OP1a physical CBE essence delta offset differs".into());
        }
    }
    Ok(())
}
#[derive(Serialize)]
pub(super) struct Physical {
    pub sha256: String,
    pub bytes: u64,
    pub picture_klv_offsets: Vec<u64>,
    pub left_klv_offsets: Vec<u64>,
    pub right_klv_offsets: Vec<u64>,
    pub constant_edit_unit_bytes: usize,
    pub physical_partition_offsets: Vec<u64>,
    pub picture_descriptor_sha256: String,
}
pub(super) fn scan(
    path: &Path,
    rows: &[FrameReceipt],
    audio: &Audio,
    tc: u64,
    max: u64,
) -> Result<Physical, String> {
    let count = rows.len() as u64;
    let mut s = Scan::open(path, max)?;
    let h = s.next()?;
    let header = part(&h, HEADER, 0, None)?;
    if header.footer <= s.pos
        || header.header == 0
        || header.header > 1 << 20
        || header.index != 0
        || header.index_sid != 0
        || header.body_offset != 0
        || header.body_sid != 0
    {
        return Err("OP1a physical header partition byte counts differ".into());
    }
    let end = s.pos + header.header;
    let p = s.next()?;
    primer(&p)?;
    let mut ids = BTreeSet::new();
    let mut timecodes = 0;
    let mut desc = None;
    let mut counts = BTreeMap::<String, usize>::new();
    while s.pos < end {
        let k = s.next()?;
        let key = hex(&k.key);
        if is(&k.key, CDCI) || is(&k.key, WAVE) || is(&k.key, TC) {
            if let Some(id) = descriptor(&k, count, tc)? {
                if !ids.insert(id) {
                    return Err("OP1a duplicate physical linked track descriptor".into());
                }
                if id == 1001 {
                    desc = Some(sha256_hex(&k.value));
                }
            } else {
                timecodes += 1;
            }
        } else if is(&k.key, FILL) {
            if k.value.iter().any(|x| *x != 0) || s.pos != end {
                return Err("OP1a invalid physical header padding".into());
            }
        } else if !matches!(
            key.as_str(),
            "060e2b34025301010d01010101012f00"
                | "060e2b34025301010d01010101013000"
                | "060e2b34025301010d01010101011800"
                | "060e2b34025301010d01010101012300"
                | "060e2b34025301010d01010101013600"
                | "060e2b34025301010d01010101013700"
                | "060e2b34025301010d01010101013b00"
                | "060e2b34025301010d01010101010f00"
                | "060e2b34025301010d01010101011100"
                | "060e2b34025301010d01010101014400"
                | "060e2b34025301010d01010101016b00"
                | "060e2b34025301010d01010101016c00"
        ) {
            return Err("OP1a unexpected physical header metadata set".into());
        }
        *counts.entry(key).or_default() += 1;
    }
    if s.pos != end || ids != BTreeSet::from([1001, 2001, 2002]) || timecodes != 2 {
        return Err("OP1a physical header descriptor/timecode count differs".into());
    }
    for (k, num) in [
        ("060e2b34025301010d01010101012f00", 1),
        ("060e2b34025301010d01010101013000", 1),
        ("060e2b34025301010d01010101011800", 1),
        ("060e2b34025301010d01010101012300", 1),
        ("060e2b34025301010d01010101013600", 1),
        ("060e2b34025301010d01010101013700", 1),
        ("060e2b34025301010d01010101013b00", 8),
        ("060e2b34025301010d01010101010f00", 8),
        ("060e2b34025301010d01010101011100", 6),
        ("060e2b34025301010d01010101014400", 1),
        ("060e2b34025301010d01010101016b00", 2),
        ("060e2b34025301010d01010101016c00", 1),
        (FILL, 1),
    ] {
        if counts.get(k) != Some(&num) {
            return Err("OP1a physical header track/package/MCA inventory differs".into());
        }
    }
    let ix = s.next()?;
    let pi = part(&ix, BODY, 0, Some(header.footer))?;
    if pi.header != 0
        || pi.index != 130
        || pi.index_sid != 1
        || pi.body_offset != 0
        || pi.body_sid != 0
    {
        return Err("OP1a physical CBE index partition descriptor differs".into());
    }
    let ix_end = s.pos + pi.index;
    cbe(&s.next()?, count)?;
    if s.pos != ix_end {
        return Err("OP1a physical index byte count differs".into());
    }
    let mut parts = vec![(0, 0u64), (0, ix.at)];
    let mut prev = ix.at;
    let (mut pictures, mut left, mut right) = (Vec::new(), Vec::new(), Vec::new());
    for (i, row) in rows.iter().enumerate() {
        let k = s.next()?;
        let p = part(&k, BODY, prev, Some(header.footer))?;
        if p.header != 0
            || p.index != 0
            || p.index_sid != 0
            || p.body_sid != 2
            || p.body_offset != i as u64 * EDIT as u64
        {
            return Err(
                "OP1a physical per-edit-unit body partition/index stream offset differs".into(),
            );
        }
        prev = k.at;
        parts.push((2, k.at));
        let v = s.next()?;
        if !is(&v.key, PIC) || v.value.len() != VC3 || sha256_hex(&v.value) != row.vc3_sha256 {
            return Err(
                "OP1a physical VC-3 picture KLV differs from authored compressed unit".into(),
            );
        }
        check_vc3(&v.value)?;
        pictures.push(v.at);
        let l = s.next()?;
        let r = s.next()?;
        let a = i * MONO;
        let b = a + MONO;
        if !is(&l.key, LEFT)
            || !is(&r.key, RIGHT)
            || l.value.as_slice() != &audio.left[a..b]
            || r.value.as_slice() != &audio.right[a..b]
        {
            return Err(
                "OP1a physical per-edit-unit exact PCM24 FL/FR track payload differs".into(),
            );
        }
        if l.at != v.at + VC3 as u64 + 20
            || r.at != l.at + MONO as u64 + 20
            || s.pos != v.at + EDIT as u64
        {
            return Err("OP1a physical edit unit/delta offsets differ from CBE index".into());
        }
        left.push(l.at);
        right.push(r.at);
    }
    let f = s.next()?;
    let p = part(&f, FOOTER, prev, Some(header.footer))?;
    if f.at != header.footer
        || p.header != 0
        || p.index != 0
        || p.index_sid != 0
        || p.body_offset != 0
        || p.body_sid != 0
    {
        return Err("OP1a physical footer partition/missing essence differs".into());
    }
    parts.push((0, f.at));
    let rip = s.next()?;
    if !is(&rip.key, RIP)
        || rip.value.len() != parts.len() * 12 + 4
        || be32(&rip.value[rip.value.len() - 4..]) as usize != rip.value.len() + 20
        || s.pos != s.len
    {
        return Err("OP1a physical random index pack/full file extent differs".into());
    }
    for ((sid, at), v) in parts.iter().zip(rip.value.chunks_exact(12)) {
        if be32(v) != *sid || be64(&v[4..]) != *at {
            return Err("OP1a physical RIP partition identity differs".into());
        }
    }
    if s.file.read(&mut [0]).map_err(io)? != 0 || s.file.metadata().map_err(io)?.len() != s.len {
        return Err("OP1a physical MXF grew during verification".into());
    }
    Ok(Physical {
        sha256: s.hash.finish_hex(),
        bytes: s.len,
        picture_klv_offsets: pictures,
        left_klv_offsets: left,
        right_klv_offsets: right,
        constant_edit_unit_bytes: EDIT,
        physical_partition_offsets: parts.iter().map(|r| r.1).collect(),
        picture_descriptor_sha256: desc.ok_or("OP1a physical CDCI descriptor missing")?,
    })
}

fn child<'a, 'i>(
    n: roxmltree::Node<'a, 'i>,
    name: &str,
) -> Result<roxmltree::Node<'a, 'i>, String> {
    let mut iter = n
        .children()
        .filter(|v| v.is_element() && v.tag_name().name() == name);
    let q = iter
        .next()
        .ok_or_else(|| format!("OP1a BBC SDK metadata missing {name}"))?;
    if iter.next().is_some() {
        return Err(format!("OP1a BBC SDK metadata duplicate {name}"));
    }
    Ok(q)
}
fn text(n: roxmltree::Node, name: &str) -> Result<String, String> {
    Ok(child(n, name)?
        .text()
        .ok_or("OP1a BBC SDK empty metadata item")?
        .to_owned())
}
fn eq(n: roxmltree::Node, name: &str, want: &str) -> Result<(), String> {
    if text(n, name)? != want {
        return Err(format!("OP1a BBC SDK metadata {name} differs"));
    }
    Ok(())
}
fn attr(n: roxmltree::Node, key: &str, want: &str) -> Result<(), String> {
    if n.attribute(key) != Some(want) {
        return Err(format!("OP1a BBC SDK metadata attribute {key} differs"));
    }
    Ok(())
}
fn array<'a, 'i>(
    n: roxmltree::Node<'a, 'i>,
    name: &str,
    item: &str,
    count: usize,
) -> Result<Vec<roxmltree::Node<'a, 'i>>, String> {
    let n = child(n, name)?;
    attr(n, "size", &count.to_string())?;
    let v: Vec<_> = n.children().filter(|v| v.is_element()).collect();
    if v.len() != count
        || v.iter().enumerate().any(|(i, v)| {
            v.tag_name().name() != item
                || v.attribute("index").and_then(|x| x.parse::<usize>().ok()) != Some(i)
        })
    {
        return Err(format!("OP1a BBC SDK {name} array inventory differs"));
    }
    Ok(v)
}
fn clock(n: roxmltree::Node, count: usize) -> Result<(), String> {
    eq(n, "edit_rate", "25/1")?;
    attr(child(n, "duration")?, "count", &count.to_string())?;
    if n.children().any(|q| {
        q.is_element()
            && matches!(
                q.tag_name().name(),
                "lead_filler_offset" | "precharge" | "rollout" | "max_precharge" | "max_rollout"
            )
    }) {
        return Err("OP1a BBC SDK reports unsupported offset/filler/rollout".into());
    }
    Ok(())
}
fn uuid(s: &str) -> bool {
    s.starts_with("urn:uuid:")
        && s.len() == 45
        && s[9..]
            .bytes()
            .filter(|b| *b != b'-')
            .all(|b| b.is_ascii_hexdigit())
}
pub(super) fn sdk(xml: &[u8], count: usize, tc: &str) -> Result<Value, String> {
    sdk_tracks(xml, count, tc, [1001, 2001, 2002])
}
pub(crate) fn sdk_tracks(
    xml: &[u8],
    count: usize,
    tc: &str,
    ids: [u32; 3],
) -> Result<Value, String> {
    let src = std::str::from_utf8(xml).map_err(|_| "OP1a SDK report invalid UTF8")?;
    let doc = roxmltree::Document::parse(src).map_err(|e| format!("OP1a SDK XML: {e}"))?;
    let root = doc.root_element();
    if root.tag_name().name() != "bmx"
        || root.tag_name().namespace() != Some("http://bbc.co.uk/rd/bmx/201312")
    {
        return Err("OP1a BBC SDK report namespace differs".into());
    }
    let app = child(root, "application")?;
    eq(app, "name", "mxf2raw")?;
    eq(app, "lib_version", SDK)?;
    let file = array(root, "files", "file", 1)?[0];
    let op = child(file, "op_label")?;
    if op.text() != Some("OP1A") {
        return Err("OP1a BBC SDK operational pattern differs".into());
    }
    attr(op, "external_essence", "false")?;
    attr(op, "non_stream", "false")?;
    attr(op, "multi_track", "true")?;
    eq(file, "frame_wrapped", "true")?;
    eq(file, "mxf_version", "1.3")?;
    let clip = child(root, "clip")?;
    clock(clip, count)?;
    let tc_node = child(clip, "start_timecodes")?;
    eq(tc_node, "material", tc)?;
    eq(tc_node, "file_source", tc)?;
    let tracks = array(clip, "tracks", "track", 3)?;
    let mut groups = Vec::new();
    let mut labels = BTreeSet::new();
    for (i, t) in tracks.into_iter().enumerate() {
        clock(t, count)?;
        eq(t, "essence_kind", if i == 0 { "Picture" } else { "Sound" })?;
        eq(
            t,
            "essence_type",
            if i == 0 { "VC3_1080p_1235" } else { "WAVE_PCM" },
        )?;
        let pack = array(t, "packages", "package", 1)?[0];
        let fs = child(pack, "file_source")?;
        let id = ids[i].to_string();
        eq(child(pack, "material")?, "track_id", &id)?;
        eq(fs, "track_id", &id)?;
        eq(
            fs,
            "track_number",
            match i {
                0 => "0x15010c00",
                1 => "0x16020100",
                _ => "0x16020101",
            },
        )?;
        if i == 0 {
            let p = child(t, "picture_descriptor")?;
            for (k, v) in [
                (
                    "coding_label",
                    "urn:smpte:ul:060e2b34.0401010a.04010202.71010000",
                ),
                ("stored_width", "1920"),
                ("stored_height", "1080"),
                ("display_width", "1920"),
                ("display_height", "1080"),
                ("aspect_ratio", "16/9"),
            ] {
                eq(p, k, v)?
            }
            attr(child(p, "signal_standard")?, "value", "4")?;
            attr(child(p, "frame_layout")?, "value", "0")?;
            let c = child(p, "cdci_descriptor")?;
            for (k, v) in [
                ("component_depth", "10"),
                ("horiz_subsamp", "2"),
                ("vert_subsamp", "1"),
            ] {
                eq(c, k, v)?
            }
            attr(child(c, "color_siting")?, "value", "4")?;
        } else {
            let p = child(t, "sound_descriptor")?;
            for (k, v) in [
                ("sampling_rate", "48000/1"),
                ("bits_per_sample", "24"),
                ("block_align", "3"),
                ("channel_count", "1"),
            ] {
                eq(p, k, v)?
            }
            let m = child(p, "mca_labels")?;
            let role = if i == 1 { "chL" } else { "chR" };
            eq(m, "channel_summary", role)?;
            eq(m, "sg_summary", "sgST")?;
            let channel = array(m, "channels", "channel", 1)?[0];
            eq(channel, "index", "0")?;
            eq(channel, "id", "1")?;
            let l = array(channel, "labels", "channel_label", 1)?[0];
            eq(l, "tag_symbol", role)?;
            eq(
                l,
                "dict_id",
                if i == 1 {
                    "urn:smpte:ul:060e2b34.0401010d.03020101.00000000"
                } else {
                    "urn:smpte:ul:060e2b34.0401010d.03020102.00000000"
                },
            )?;
            let id = text(l, "link_id")?;
            if !uuid(&id) || !labels.insert(id) {
                return Err("OP1a BBC SDK MCA channel label identity differs".into());
            }
            let sg = array(m, "soundfield_groups", "soundfield_group", 1)?[0];
            eq(sg, "tag_symbol", "sgST")?;
            eq(
                sg,
                "dict_id",
                "urn:smpte:ul:060e2b34.0401010d.03020220.01000000",
            )?;
            let g = text(sg, "link_id")?;
            if !uuid(&g) || text(l, "sg_link_id")? != g {
                return Err("OP1a BBC SDK MCA stereo group channel link differs".into());
            }
            groups.push(g);
        }
    }
    if groups.len() != 2 || groups[0] != groups[1] {
        return Err(
            "OP1a BBC SDK actual FL/FR tracks do not belong to same stereo MCA soundfield".into(),
        );
    }
    if root
        .descendants()
        .any(|n| n.is_element() && matches!(n.tag_name().name(), "warning" | "error" | "fatal"))
    {
        return Err("OP1a BBC SDK reported a warning/error in physical verification".into());
    }
    let check = child(root, "checks")?;
    eq(check, "is_complete", "true")?;
    eq(check, "last_frame", "true")?;
    Ok(
        json!({"sdk_version":SDK,"operational_pattern":"OP1a","frame_wrapped":true,"edit_rate":"25/1","edit_units":count,"material_timecode":tc,"file_source_timecode":tc,"picture":{"track_id":ids[0],"codec":"VC3_1080p_1235","component_depth":10,"stored":[W,H],"display":[W,H],"chroma":"co-sited YCbCr422 (legacy Rec601 descriptor value4)"},"audio":[{"track_id":ids[1],"role":"FL","mca":"chL"},{"track_id":ids[2],"role":"FR","mca":"chR"}],"audio_mca_stereo_link_id":groups[0],"complete_and_last_indexed_edit_unit_checked":true,"report_sha256":sha256_hex(xml)}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn op1a_exact_pcm_stereo_silence_and_sample_boundary() {
        let mut a = Audio {
            data: Vec::new(),
            left: Vec::new(),
            right: Vec::new(),
        };
        for i in 0..AUDIO_FRAME {
            let left = (i as i32 * 1237 - 8388608).to_le_bytes();
            let right = [0u8; 3];
            a.left.extend_from_slice(&left[..3]);
            a.right.extend_from_slice(&right);
            a.data.extend_from_slice(&left[..3]);
            a.data.extend_from_slice(&right);
        }
        let w = canonical_wav(&a);
        let r = audio(&w, 1).unwrap();
        assert_eq!(r.data, a.data);
        assert_eq!(r.left, a.left);
        assert_eq!(r.right, a.right);
        assert!(audio(&w, 2).err().unwrap().contains("1920"));
        let mut b = w.clone();
        b[24..28].copy_from_slice(&44100u32.to_le_bytes());
        assert!(audio(&b, 1).is_err());
        let mut bwf = w.clone();
        bwf.splice(36..36, b"bext\x00\x00\x00\x00".iter().copied());
        let n = (bwf.len() - 8) as u32;
        bwf[4..8].copy_from_slice(&n.to_le_bytes());
        assert!(audio(&bwf, 1).is_err());
    }
    #[test]
    fn op1a_strict_vc3_cid_and_physical_cbe_delta() {
        let mut b = vec![0u8; VC3];
        b[..6].copy_from_slice(&[0, 0, 2, 0x80, 1, 1]);
        b[24..26].copy_from_slice(&1080u16.to_be_bytes());
        b[26..28].copy_from_slice(&1920u16.to_be_bytes());
        b[33] = 0x40;
        b[40..44].copy_from_slice(&1235u32.to_be_bytes());
        check_vc3(&b).unwrap();
        b[33] = 0x20;
        assert!(check_vc3(&b).is_err());
        b[33] = 0x40;
        b[43] ^= 1;
        assert!(check_vc3(&b).is_err());
        let mut v = Vec::new();
        let mut add = |t: u16, b: &[u8]| {
            v.extend_from_slice(&t.to_be_bytes());
            v.extend_from_slice(&(b.len() as u16).to_be_bytes());
            v.extend_from_slice(b);
        };
        add(0x3c0a, &[1; 16]);
        add(0x3f0b, &((25u64 << 32) | 1).to_be_bytes());
        add(0x3f0c, &0u64.to_be_bytes());
        add(0x3f0d, &2u64.to_be_bytes());
        add(0x3f05, &(EDIT as u32).to_be_bytes());
        add(0x3f06, &1u32.to_be_bytes());
        add(0x3f07, &2u32.to_be_bytes());
        let mut deltas = Vec::new();
        deltas.extend_from_slice(&3u32.to_be_bytes());
        deltas.extend_from_slice(&6u32.to_be_bytes());
        for i in [0, VC3 + 20, VC3 + MONO + 40] {
            deltas.extend_from_slice(&[0, 0]);
            deltas.extend_from_slice(&(i as u32).to_be_bytes());
        }
        add(0x3f09, &deltas);
        let mut k = Klv {
            key: ul(INDEX),
            value: v,
            at: 0,
        };
        cbe(&k, 2).unwrap();
        let last = k.value.len() - 1;
        k.value[last] ^= 1;
        assert!(cbe(&k, 2).is_err());
    }
}

#[path = "foreign.rs"]
mod foreign;
pub(crate) use foreign::{inspect_foreign, Foreign, ForeignUnit};
