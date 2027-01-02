//! Bounded producer-independent physical preflight of ONE admitted foreign
//! frame-wrapped OP1a family, before any external reader opens the copy.
//! All recognized local property ULs, field lengths, arrays, references,
//! complete package graph, fixed CBE and actual KLV payload geometry checked.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ForeignUnit {
    pub source_ordinal: u64,
    pub vc3_sha256: String,
    pub fl_sha256: String,
    pub fr_sha256: String,
}
pub(crate) struct Foreign {
    pub bytes: u64,
    pub sha256: String,
    pub count: u64,
    pub timecode: u64,
    pub track_ids: [u32; 3],
    // Actual physical package identities from the same full guarded scan.
    // Internal evidence only; not part of the public review document.
    pub material_umid: [u8;32],
    pub source_umid: [u8;32],
    pub rows: Vec<ForeignUnit>,
    pub left: Vec<u8>,
    pub right: Vec<u8>,
    pub vc3_sha256: String,
    pub picture_klv_offsets: Vec<u64>,
    pub body_partition_offsets: Vec<u64>,
}
struct Set {
    kind: u8,
    fields: BTreeMap<u16, Vec<u8>>,
}
impl Set {
    fn v(&self, t: u16) -> Result<&[u8], String> {
        self.fields
            .get(&t)
            .map(Vec::as_slice)
            .ok_or_else(|| format!("foreign OP1a required property {t:04x} missing"))
    }
    fn f(&self, t: u16, len: usize) -> Result<&[u8], String> {
        self.v(t).and_then(|v| {
            if v.len() == len {
                Ok(v)
            } else {
                Err(format!("foreign OP1a property {t:04x} length differs"))
            }
        })
    }
    fn n(&self, t: u16, len: usize, want: u64) -> Result<(), String> {
        let v = self.f(t, len)?;
        if v.iter().fold(0u64, |a, b| (a << 8) | u64::from(*b)) != want {
            return Err(format!("foreign OP1a physical field {t:04x} differs"));
        }
        Ok(())
    }
    fn num(&self, t: u16, len: usize) -> Result<u64, String> {
        Ok(self
            .f(t, len)?
            .iter()
            .fold(0u64, |a, b| (a << 8) | u64::from(*b)))
    }
    fn l(&self, t: u16, want: &str) -> Result<(), String> {
        if !is(self.f(t, 16)?, want) {
            return Err(format!("foreign OP1a physical UL property {t:04x} differs"));
        }
        Ok(())
    }
    fn uid(&self, t: u16) -> Result<[u8; 16], String> {
        let b: [u8; 16] = self.f(t, 16)?.try_into().unwrap();
        if b == [0; 16] {
            return Err("foreign OP1a null strong reference/instance UID".into());
        }
        Ok(b)
    }
    fn refs(&self, t: u16, count: usize) -> Result<Vec<[u8; 16]>, String> {
        let b = self.v(t)?;
        let rows = array16(b, count)?;
        let mut seen = BTreeSet::new();
        if rows.iter().any(|q| *q == [0; 16] || !seen.insert(*q)) {
            return Err("foreign OP1a null/duplicate strong-reference array identity".into());
        }
        Ok(rows)
    }
    fn text(&self, t: u16) -> Result<String, String> {
        utf16(self.v(t)?)
    }
}
fn utf16(b: &[u8]) -> Result<String, String> {
    if b.len() < 2 || b.len() > 512 || b.len() % 2 != 0 {
        return Err("foreign OP1a bounded UTF-16 text size invalid".into());
    }
    let v = b.chunks_exact(2).map(be16).collect::<Vec<_>>();
    if v.last() != Some(&0) || v[..v.len() - 1].contains(&0) {
        return Err("foreign OP1a text terminator invalid".into());
    }
    let text =
        String::from_utf16(&v[..v.len() - 1]).map_err(|_| "foreign OP1a invalid UTF-16 text")?;
    if text.chars().any(char::is_control) {
        return Err("foreign OP1a text control characters refused".into());
    }
    Ok(text)
}
fn array16(b: &[u8], count: usize) -> Result<Vec<[u8; 16]>, String> {
    if count > 8 || b.len() != 8 + 16 * count || be32(b) as usize != count || be32(&b[4..]) != 16 {
        return Err(
            "foreign OP1a physical reference/UL array declared allocation extent differs".into(),
        );
    }
    Ok(b[8..]
        .chunks_exact(16)
        .map(|x| x.try_into().unwrap())
        .collect())
}
fn primer_foreign(k: &Klv) -> Result<BTreeMap<u16, u16>, String> {
    let mut known = BTreeMap::new();
    for (t, u) in [
        (0x0201, "060e2b34010101020407010000000000"),
        (0x0202, "060e2b34010101020702020101030000"),
        (0x1001, "060e2b34010101020601010406090000"),
        (0x1101, "060e2b34010101020601010301000000"),
        (0x1102, "060e2b34010101020601010302000000"),
        (0x1201, "060e2b34010101020702010301040000"),
        (0x1501, "060e2b34010101020702010301050000"),
        (0x1502, "060e2b34010101020404010102060000"),
        (0x1503, "060e2b34010101010404010105000000"),
        (0x1901, "060e2b34010101020601010405010000"),
        (0x1902, "060e2b34010101020601010405020000"),
        (0x2701, "060e2b34010101020601010601000000"),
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
        (0x320d, "060e2b34010101020401030205000000"),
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
        (0x3b02, "060e2b34010101020702011002040000"),
        (0x3b03, "060e2b34010101020601010402010000"),
        (0x3b05, "060e2b34010101020301020105000000"),
        (0x3b06, "060e2b34010101020601010406040000"),
        (0x3b09, "060e2b34010101050102020300000000"),
        (0x3b0a, "060e2b34010101050102021002010000"),
        (0x3b0b, "060e2b34010101050102021002020000"),
        (0x3c01, "060e2b34010101020520070102010000"),
        (0x3c02, "060e2b34010101020520070103010000"),
        (0x3c03, "060e2b34010101020520070104000000"),
        (0x3c04, "060e2b34010101020520070105010000"),
        (0x3c05, "060e2b34010101020520070107000000"),
        (0x3c06, "060e2b34010101020702011002030000"),
        (0x3c07, "060e2b3401010102052007010a000000"),
        (0x3c08, "060e2b34010101020520070106010000"),
        (0x3c09, "060e2b34010101020520070101000000"),
        (0x3c0a, "060e2b34010101010101150200000000"),
        (0x3d01, "060e2b34010101040402030304000000"),
        (0x3d03, "060e2b34010101050402030101010000"),
        (0x3d07, "060e2b34010101050402010104000000"),
        (0x3d09, "060e2b34010101050402030305000000"),
        (0x3d0a, "060e2b34010101050402030201000000"),
        (0x3f01, "060e2b340101010406010104060b0000"),
        (0x3f06, "060e2b34010101040103040500000000"),
        (0x3f07, "060e2b34010101040103040400000000"),
        (0x4401, "060e2b34010101010101151000000000"),
        (0x4402, "060e2b34010101010103030201000000"),
        (0x4403, "060e2b34010101020601010406050000"),
        (0x4404, "060e2b34010101020702011002050000"),
        (0x4405, "060e2b34010101020702011001030000"),
        (0x4701, "060e2b34010101020601010402030000"),
        (0x4801, "060e2b34010101020107010100000000"),
        (0x4802, "060e2b34010101020107010201000000"),
        (0x4803, "060e2b34010101020601010402040000"),
        (0x4804, "060e2b34010101020104010300000000"),
        (0x4b01, "060e2b34010101020530040500000000"),
        (0x4b02, "060e2b34010101020702010301030000"),
        (0xfffa, "060e2b340101010e0103070106000000"),
        (0xfffb, "060e2b340101010e0103070103000000"),
        (0xfffc, "060e2b340101010e0103070102000000"),
        (0xfffd, "060e2b340101010e0103070101000000"),
        (0xfffe, "060e2b34010101090601010406100000"),
        (0xffff, "060e2b340101010e0103070105000000"),
    ] {
        known.insert(ul(u), t);
    }
    let b = &k.value;
    if !is(&k.key, PRIMER)
        || b.len() < 8
        || be32(&b[4..]) != 18
        || be32(b) as usize > known.len()
        || be32(b) as usize * 18 + 8 != b.len()
    {
        return Err("foreign OP1a physical primer count/allocation extent invalid".into());
    }
    let mut map = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for r in b[8..].chunks_exact(18) {
        let u: [u8; 16] = r[2..].try_into().unwrap();
        let t = *known
            .get(&u)
            .ok_or("foreign OP1a unsupported primer property UL")?;
        if map.insert(be16(r), t).is_some() || !seen.insert(t) {
            return Err("foreign OP1a duplicate/contradictory primer mapping".into());
        }
    }
    Ok(map)
}
fn set(k: Klv, map: &BTreeMap<u16, u16>) -> Result<Set, String> {
    let key = hex(&k.key);
    if !key.starts_with("060e2b34025301010d0101010101") || k.key[15] != 0 {
        return Err("foreign OP1a unsupported local metadata set".into());
    }
    let kind = k.key[14];
    let m = local(&k.value)?;
    if m.len() > 32 {
        return Err("foreign OP1a local metadata field count outside strict profile".into());
    }
    let mut fields = BTreeMap::new();
    for (tag, v) in m {
        let t = *map
            .get(&tag)
            .ok_or("foreign OP1a unregistered local metadata tag")?;
        if fields.insert(t, v.to_vec()).is_some() {
            return Err("foreign OP1a duplicate canonical property".into());
        }
    }
    let s = Set { kind, fields };
    // Zero marks a bounded string, 0xffff a typed array (explicitly checked
    // below); everything else has an exact physical fixed-size extent.
    let schema: &[(u16, usize)] =
        match kind {
            0x2f => &[
                (0x3c0a, 16),
                (0x3b02, 8),
                (0x3b03, 16),
                (0x3b05, 2),
                (0x3b06, 24),
                (0x3b09, 16),
                (0x3b0a, 56),
                (0x3b0b, 8),
            ],
            0x30 => &[
                (0x3c0a, 16),
                (0x3c09, 16),
                (0x3c06, 8),
                (0x3c01, 0),
                (0x3c02, 0),
                (0x3c03, 10),
                (0x3c04, 0),
                (0x3c05, 16),
                (0x3c07, 10),
                (0x3c08, 0),
            ],
            0x18 => &[(0x3c0a, 16), (0x1901, 40), (0x1902, 24)],
            0x23 => &[(0x3c0a, 16), (0x2701, 32), (0x3f06, 4), (0x3f07, 4)],
            0x36 => &[
                (0x3c0a, 16),
                (0x4401, 32),
                (0x4403, 72),
                (0x4404, 8),
                (0x4405, 8),
            ],
            0x37 => &[
                (0x3c0a, 16),
                (0x4401, 32),
                (0x4403, 72),
                (0x4404, 8),
                (0x4405, 8),
                (0x4701, 16),
            ],
            0x3b => &[
                (0x3c0a, 16),
                (0x4801, 4),
                (0x4802, 0),
                (0x4803, 16),
                (0x4804, 4),
                (0x4b01, 8),
                (0x4b02, 8),
            ],
            0x0f => &[(0x3c0a, 16), (0x0201, 16), (0x0202, 8), (0x1001, 24)],
            0x14 => &[
                (0x3c0a, 16),
                (0x0201, 16),
                (0x0202, 8),
                (0x1501, 8),
                (0x1502, 2),
                (0x1503, 1),
            ],
            0x44 => &[
                (0x3c0a, 16),
                (0x3001, 8),
                (0x3002, 8),
                (0x3004, 16),
                (0x3f01, 56),
            ],
            0x11 => &[
                (0x3c0a, 16),
                (0x0201, 16),
                (0x0202, 8),
                (0x1201, 8),
                (0x1101, 32),
                (0x1102, 4),
            ],
            0x28 => &[
                (0x3c0a, 16),
                (0x3001, 8),
                (0x3002, 8),
                (0x3004, 16),
                (0x3006, 4),
                (0x3201, 16),
                (0x3202, 4),
                (0x3203, 4),
                (0x3204, 4),
                (0x3205, 4),
                (0x3208, 4),
                (0x3209, 4),
                (0x320c, 1),
                (0x320d, 16),
                (0x320e, 8),
                (0x3210, 16),
                (0x3215, 1),
                (0x3219, 16),
                (0x321a, 16),
                (0x3301, 4),
                (0x3302, 4),
                (0x3303, 1),
                (0x3304, 4),
                (0x3305, 4),
                (0x3306, 4),
                (0x3308, 4),
            ],
            0x48 => &[
                (0x3c0a, 16),
                (0x3001, 8),
                (0x3002, 8),
                (0x3004, 16),
                (0x3006, 4),
                (0x3d01, 4),
                (0x3d03, 8),
                (0x3d07, 4),
                (0x3d09, 4),
                (0x3d0a, 2),
                (0xfffe, 0xffff),
            ],
            0x6c => &[
                (0x3c0a, 16),
                (0xfffb, 0),
                (0xfffc, 0),
                (0xfffd, 16),
                (0xffff, 16),
            ],
            0x6b => &[
                (0x3c0a, 16),
                (0xfffa, 16),
                (0xfffb, 0),
                (0xfffc, 0),
                (0xfffd, 16),
                (0xffff, 16),
            ],
            _ => return Err(
                "foreign OP1a unsupported metadata set, external locator or alternate descriptor"
                    .into(),
            ),
        };
    for (t, z) in schema {
        match *z {
            0 => {
                s.text(*t)?;
            }
            0xffff => {
                let v = s.v(*t)?;
                if !matches!(v.len(), 24 | 40) {
                    return Err(
                        "foreign OP1a bounded MCA descriptor reference list extent differs".into(),
                    );
                }
                s.refs(*t, (v.len() - 8) / 16)?;
            }
            _ => {
                s.f(*t, *z)?;
            }
        }
    }
    for t in s.fields.keys() {
        if !schema.iter().any(|(k, _)| k == t) {
            if matches!(kind, 0x36 | 0x37) && *t == 0x4402 {
                s.text(*t)?;
            } else {
                return Err("foreign OP1a unsupported local property; no implicit alternate metadata or locator".into());
            }
        }
    }
    s.uid(0x3c0a)?;
    // Bound all array count and element widths before SDK opens source.
    match kind {
        0x2f => {
            s.refs(0x3b06, 1)?;
            let e = array16(s.v(0x3b0a)?, 3)?;
            if e.into_iter().collect::<BTreeSet<_>>()
                != BTreeSet::from([ul(PCM_EC), ul(VC3_EC), ul(GENERIC)])
            {
                return Err("foreign OP1a Preface essence containers differ".into());
            }
            array16(s.v(0x3b0b)?, 0)?;
            s.uid(0x3b03)?;
            s.l(0x3b09, OP)?;
        }
        0x18 => {
            s.refs(0x1901, 2)?;
            s.refs(0x1902, 1)?;
        }
        0x36 | 0x37 => {
            s.refs(0x4403, 4)?;
            if kind == 0x37 {
                s.uid(0x4701)?;
            }
        }
        0x3b => {
            s.uid(0x4803)?;
        }
        0x0f => {
            s.refs(0x1001, 1)?;
        }
        0x44 => {
            s.refs(0x3f01, 3)?;
        }
        0x28 => {
            if s.v(0x320d)? != [0, 0, 0, 2, 0, 0, 0, 4, 0, 0, 0, 42, 0, 0, 0, 0] {
                return Err("foreign OP1a exact progressive video line map differs".into());
            }
        }
        _ => {}
    }
    Ok(s)
}
const TC_DEF: &str = "060e2b34040101010103020101000000";
const PIC_DEF: &str = "060e2b34040101010103020201000000";
const SOUND_DEF: &str = "060e2b34040101010103020202000000";
struct Track<'a> {
    id: u32,
    num: u32,
    kind: u8,
    seq: &'a Set,
    component: &'a Set,
}
fn ref_set<'a>(
    sets: &'a BTreeMap<[u8; 16], Set>,
    id: [u8; 16],
    kind: u8,
    seen: &mut BTreeSet<[u8; 16]>,
) -> Result<&'a Set, String> {
    let s = sets
        .get(&id)
        .filter(|v| v.kind == kind)
        .ok_or("foreign OP1a missing or wrong-type metadata strong reference")?;
    if !seen.insert(id) {
        return Err("foreign OP1a duplicate/cyclic strong reference in package graph".into());
    }
    Ok(s)
}
fn tracks<'a>(
    sets: &'a BTreeMap<[u8; 16], Set>,
    p: &Set,
    count: u64,
    seen: &mut BTreeSet<[u8; 16]>,
) -> Result<Vec<Track<'a>>, String> {
    let mut out = Vec::new();
    let mut ids = BTreeSet::new();
    for id in p.refs(0x4403, 4)? {
        let t = ref_set(sets, id, 0x3b, seen)?;
        let id = t.num(0x4801, 4)? as u32;
        if id == 0 || !ids.insert(id) {
            return Err("foreign OP1a duplicate/null track ID".into());
        }
        t.n(0x4b01, 8, 25u64 << 32 | 1)?;
        t.n(0x4b02, 8, 0)?;
        let q = ref_set(sets, t.uid(0x4803)?, 0x0f, seen)?;
        q.n(0x0202, 8, count)?;
        let kind = if is(q.f(0x0201, 16)?, TC_DEF) {
            0
        } else if is(q.f(0x0201, 16)?, PIC_DEF) {
            1
        } else if is(q.f(0x0201, 16)?, SOUND_DEF) {
            2
        } else {
            return Err("foreign OP1a unexpected data definition".into());
        };
        let c = ref_set(
            sets,
            q.refs(0x1001, 1)?[0],
            if kind == 0 { 0x14 } else { 0x11 },
            seen,
        )?;
        if c.f(0x0201, 16)? != q.f(0x0201, 16)? {
            return Err("foreign OP1a sequence/component data definition differs".into());
        }
        c.n(0x0202, 8, count)?;
        out.push(Track {
            id,
            num: t.num(0x4804, 4)? as u32,
            kind,
            seq: q,
            component: c,
        });
    }
    if out.iter().filter(|v| v.kind == 0).count() != 1
        || out.iter().filter(|v| v.kind == 1).count() != 1
        || out.iter().filter(|v| v.kind == 2).count() != 2
    {
        return Err(
            "foreign OP1a package must have one TC/picture and two physical sound tracks".into(),
        );
    }
    Ok(out)
}
fn timing(t: &Track, count: u64) -> Result<u64, String> {
    let c = t.component;
    c.n(0x1502, 2, 25)?;
    c.n(0x1503, 1, 0)?;
    let tc = c.num(0x1501, 8)?;
    if tc.checked_add(count).is_none_or(|v| v > MAX_RECORD) {
        return Err("foreign OP1a source timecode range is not bounded non-drop day".into());
    }
    Ok(tc)
}
fn picture(s: &Set, count: u64) -> Result<(), String> {
    for (t, l, v) in [
        (0x3001, 8, 25u64 << 32 | 1),
        (0x3002, 8, count),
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
        (0x3304, 4, 64),
        (0x3305, 4, 940),
        (0x3306, 4, 897),
        (0x3308, 4, 1),
    ] {
        s.n(t, l, v)?
    }
    if s.num(0x3303, 1)? != 4 {
        return Err("foreign OP1a requires actual co-sited 4:2:2 descriptor".into());
    }
    for (t, v) in [
        (0x3004, VC3_EC),
        (0x3201, "060e2b340401010a0401020271010000"),
        (0x3210, "060e2b34040101010401010101020000"),
        (0x321a, "060e2b34040101010401010102020000"),
        (0x3219, "060e2b34040101060401010103030000"),
    ] {
        s.l(t, v)?
    }
    Ok(())
}
fn wave(s: &Set, count: u64) -> Result<(), String> {
    for (t, l, v) in [
        (0x3001, 8, 25u64 << 32 | 1),
        (0x3002, 8, count),
        (0x3d03, 8, 48000u64 << 32 | 1),
        (0x3d07, 4, 1),
        (0x3d01, 4, 24),
        (0x3d0a, 2, 3),
        (0x3d09, 4, 144000),
    ] {
        s.n(t, l, v)?
    }
    s.l(0x3004, PCM_EC)
}
fn graph(sets: &BTreeMap<[u8; 16], Set>) -> Result<(u64, u64, [u32; 3], [u8;32], [u8;32]), String> {
    let mut cnt = BTreeMap::new();
    for s in sets.values() {
        *cnt.entry(s.kind).or_insert(0) += 1
    }
    for (k, n) in [
        (0x2f, 1),
        (0x30, 1),
        (0x18, 1),
        (0x23, 1),
        (0x36, 1),
        (0x37, 1),
        (0x3b, 8),
        (0x0f, 8),
        (0x14, 2),
        (0x44, 1),
        (0x11, 6),
        (0x28, 1),
        (0x48, 2),
        (0x6c, 1),
        (0x6b, 2),
    ] {
        if cnt.get(&k) != Some(&n) {
            return Err(
                "foreign OP1a physical closed package/track/descriptor/MCA set inventory differs"
                    .into(),
            );
        }
    }
    let one = |k: u8| {
        sets.values()
            .find(|s| s.kind == k)
            .ok_or("foreign OP1a required metadata set missing")
    };
    let pic = one(0x28)?;
    let count = pic.num(0x3002, 8)?;
    if count == 0 || count > MAX_COUNT {
        return Err(
            "foreign OP1a physical declared edit unit count outside bounded profile".into(),
        );
    }
    picture(pic, count)?;
    let mut seen = BTreeSet::new();
    let pre = one(0x2f)?;
    seen.insert(pre.uid(0x3c0a)?);
    ref_set(sets, pre.refs(0x3b06, 1)?[0], 0x30, &mut seen)?;
    let content = ref_set(sets, pre.uid(0x3b03)?, 0x18, &mut seen)?;
    let ecd = ref_set(sets, content.refs(0x1902, 1)?[0], 0x23, &mut seen)?;
    ecd.n(0x3f06, 4, 1)?;
    ecd.n(0x3f07, 4, 2)?;
    let pm = one(0x36)?;
    let ps = one(0x37)?;
    let packages = content
        .refs(0x1901, 2)?
        .into_iter()
        .collect::<BTreeSet<_>>();
    if packages != BTreeSet::from([pm.uid(0x3c0a)?, ps.uid(0x3c0a)?]) {
        return Err("foreign OP1a ContentStorage package refs differ".into());
    }
    seen.extend(packages);
    let material_umid = pm.f(0x4401, 32)?;
    let source_umid = ps.f(0x4401, 32)?;
    if material_umid == source_umid
        || material_umid == [0; 32]
        || source_umid == [0; 32]
        || ecd.f(0x2701, 32)? != source_umid
    {
        return Err("foreign OP1a source/material package UMID or essence linkage differs".into());
    }
    let m = tracks(sets, pm, count, &mut seen)?;
    let s = tracks(sets, ps, count, &mut seen)?;

    let mut ids = [0u32; 3];
    let mt = m.iter().find(|t| t.kind == 0).unwrap();
    let st = s.iter().find(|t| t.kind == 0).unwrap();
    let t = timing(mt, count)?;
    if t != timing(st, count)? || mt.num != 0 || st.num != 0 {
        return Err("foreign OP1a material/file-source timecode differs".into());
    }

    for (i, num) in [0x15010c00u32, 0x16020100, 0x16020101]
        .into_iter()
        .enumerate()
    {
        let q = s
            .iter()
            .find(|t| t.num == num && t.kind == (if i == 0 { 1 } else { 2 }))
            .ok_or("foreign OP1a source tracks incompatible with fixed coded essence keys")?;
        let r = m
            .iter()
            .find(|t| t.id == q.id && t.kind == q.kind && t.num == 0)
            .ok_or("foreign OP1a material/file source track ID relationship differs")?;
        q.component.n(0x1201, 8, 0)?;
        q.component.n(0x1102, 4, 0)?;
        if q.component.f(0x1101, 32)? != [0; 32] {
            return Err("foreign OP1a physical source clip has external or recursive source package reference".into());
        }
        r.component.n(0x1201, 8, 0)?;
        r.component.n(0x1102, 4, q.id as u64)?;
        if r.component.f(0x1101, 32)? != source_umid {
            return Err(
                "foreign OP1a material clip does not link verified internal file source".into(),
            );
        }
        ids[i] = q.id;
    }
    let multi = ref_set(sets, ps.uid(0x4701)?, 0x44, &mut seen)?;
    multi.n(0x3001, 8, 25u64 << 32 | 1)?;
    multi.n(0x3002, 8, count)?;
    multi.l(0x3004, GENERIC)?;
    let descs = multi.refs(0x3f01, 3)?;
    let desc_set = descs.iter().copied().collect::<BTreeSet<_>>();
    let desc_pic = sets.values().find(|v| v.kind == 0x28).unwrap();
    if !desc_set.contains(&desc_pic.uid(0x3c0a)?) {
        return Err("foreign OP1a MultipleDescriptor does not reference picture".into());
    }
    desc_pic.n(0x3006, 4, ids[0] as u64)?;
    seen.insert(desc_pic.uid(0x3c0a)?);
    let sg = one(0x6c)?;
    sg.l(0xfffd, "060e2b340401010d0302022001000000")?;
    if sg.text(0xfffc)? != "sgST" {
        return Err("foreign OP1a MCA group is not standard stereo".into());
    }
    let sg_id = sg.uid(0x3c0a)?;
    let group_link = sg.uid(0xffff)?;
    let (mut group_ref, mut links) = (false, BTreeSet::new());
    for i in 1..=2 {
        let w = sets
            .values()
            .find(|v| v.kind == 0x48 && v.num(0x3006, 4).ok() == Some(ids[i] as u64))
            .ok_or("foreign OP1a audio descriptor linked track differs")?;
        wave(w, count)?;
        let wid = w.uid(0x3c0a)?;
        if !desc_set.contains(&wid) || !seen.insert(wid) {
            return Err("foreign OP1a audio descriptor not uniquely linked".into());
        }
        let refs = w.refs(0xfffe, (w.v(0xfffe)?.len() - 8) / 16)?;
        let mut channel = 0;
        for id in refs {
            if id == sg_id {
                group_ref = true;
                continue;
            }
            let c = ref_set(sets, id, 0x6b, &mut seen)?;
            let role = if i == 1 { "chL" } else { "chR" };
            if c.text(0xfffc)? != role
                || c.uid(0xfffa)? != group_link
                || !links.insert(c.uid(0xffff)?)
            {
                return Err("foreign OP1a actual MCA FL/FR assignment/link differs".into());
            }
            c.l(
                0xfffd,
                if i == 1 {
                    "060e2b340401010d0302010100000000"
                } else {
                    "060e2b340401010d0302010200000000"
                },
            )?;
            channel += 1;
        }
        if channel != 1 {
            return Err("foreign OP1a audio descriptor must carry one exact MCA channel".into());
        }
    }
    if !group_ref || !seen.insert(sg_id) || seen.len() != sets.len() {
        return Err(
            "foreign OP1a unreachable/extra metadata allocation or MCA graph differs".into(),
        );
    }
    Ok((count, t, ids, material_umid.try_into().unwrap(), source_umid.try_into().unwrap()))
}

pub(crate) fn inspect_foreign(
    path: &Path,
    max: u64,
    expected_sha: &str,
) -> Result<Foreign, String> {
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
        return Err("foreign OP1a bounded header partition differs".into());
    }
    let end = s
        .pos
        .checked_add(header.header)
        .filter(|n| *n <= s.len)
        .ok_or("foreign OP1a header metadata crosses original byte extent")?;
    let map = primer_foreign(&s.next()?)?;
    let mut sets = BTreeMap::new();
    while s.pos < end {
        let k = s.next()?;
        if is(&k.key, FILL) {
            if k.value.iter().any(|x| *x != 0) || s.pos != end {
                return Err("foreign OP1a invalid physical header fill".into());
            }
        } else {
            let v = set(k, &map)?;
            let id = v.uid(0x3c0a)?;
            if sets.insert(id, v).is_some() || sets.len() > 64 {
                return Err("foreign OP1a duplicate or unbounded metadata instance".into());
            }
        }
    }
    if s.pos != end {
        return Err("foreign OP1a header metadata extent differs".into());
    }
    let (count, tc, track_ids, material_umid, source_umid) = graph(&sets)?;
    let ix = s.next()?;
    let pi = part(&ix, BODY, 0, Some(header.footer))?;
    if pi.header != 0
        || pi.index != 130
        || pi.index_sid != 1
        || pi.body_offset != 0
        || pi.body_sid != 0
    {
        return Err("foreign OP1a bounded constant-byte index partition differs".into());
    }
    let ix_end = s.pos + pi.index;
    cbe(&s.next()?, count)?;
    if s.pos != ix_end {
        return Err("foreign OP1a index byte extent differs".into());
    }
    let mut parts = vec![(0, 0u64), (0, ix.at)];
    let mut prev = ix.at;
    let mut next = s.next()?;
    let mut rows = Vec::new();
    let mut left = Vec::new();
    let mut right = Vec::new();
    let mut vhash = Sha256::new();
    let mut picture_klv_offsets = Vec::new();
    let mut body_partition_offsets = Vec::new();
    crate::resource_limits::reserve(count as usize * MONO * 2 + 2 * VC3)?;
    while rows.len() < count as usize {
        let part_at = next.at;
        let p = part(&next, BODY, prev, Some(header.footer))?;
        if p.header != 0
            || p.index != 0
            || p.index_sid != 0
            || p.body_sid != 2
            || p.body_offset != rows.len() as u64 * EDIT as u64
        {
            return Err("foreign OP1a per-partition body offset/CBE stream differs".into());
        }
        prev = part_at;
        parts.push((2, part_at));
        body_partition_offsets.push(part_at);
        let start = rows.len();
        loop {
            let v = s.next()?;
            if is(&v.key, BODY) || is(&v.key, FOOTER) {
                next = v;
                break;
            }
            if !is(&v.key, PIC) || v.value.len() != VC3 || rows.len() >= count as usize {
                return Err("foreign OP1a physical VC-3 picture KLV count/extent differs".into());
            }
            check_vc3(&v.value)?;
            let l = s.next()?;
            let r = s.next()?;
            if !is(&l.key, LEFT)
                || !is(&r.key, RIGHT)
                || l.value.len() != MONO
                || r.value.len() != MONO
                || l.at != v.at + VC3 as u64 + 20
                || r.at != l.at + MONO as u64 + 20
                || s.pos != v.at + EDIT as u64
            {
                return Err(
                    "foreign OP1a physical PCM24 edit-unit cadence or CBE offsets differ".into(),
                );
            }
            vhash.update(&v.value);
            left.extend_from_slice(&l.value);
            right.extend_from_slice(&r.value);
            picture_klv_offsets.push(v.at);
            rows.push(ForeignUnit {
                source_ordinal: rows.len() as u64,
                vc3_sha256: sha256_hex(&v.value),
                fl_sha256: sha256_hex(&l.value),
                fr_sha256: sha256_hex(&r.value),
            });
        }
        if rows.len() == start {
            return Err("foreign OP1a empty body partition".into());
        }
    }
    let f = next;
    let p = part(&f, FOOTER, prev, Some(header.footer))?;
    if f.at != header.footer
        || p.header != 0
        || p.index != 0
        || p.index_sid != 0
        || p.body_offset != 0
        || p.body_sid != 0
    {
        return Err("foreign OP1a physical footer index/header allocation extent differs".into());
    }
    parts.push((0, f.at));
    let rip = s.next()?;
    if !is(&rip.key, RIP)
        || rip.value.len() != parts.len() * 12 + 4
        || be32(&rip.value[rip.value.len() - 4..]) as usize != rip.value.len() + 20
        || s.pos != s.len
    {
        return Err("foreign OP1a physical RIP/full byte extent differs".into());
    }
    for ((sid, at), v) in parts.iter().zip(rip.value.chunks_exact(12)) {
        if be32(v) != *sid || be64(&v[4..]) != *at {
            return Err("foreign OP1a RIP partition identity differs".into());
        }
    }
    if s.file.read(&mut [0]).map_err(io)? != 0 || s.file.metadata().map_err(io)?.len() != s.len {
        return Err("foreign OP1a changed during physical preflight".into());
    }
    let sha256 = s.hash.finish_hex();
    if sha256 != expected_sha {
        return Err("foreign OP1a immutable source full hash differs during preflight".into());
    }
    Ok(Foreign {
        bytes: s.len,
        sha256,
        count,
        timecode: tc,
        track_ids,
        material_umid,
        source_umid,
        rows,
        left,
        right,
        vc3_sha256: vhash.finish_hex(),
        picture_klv_offsets,
        body_partition_offsets,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foreign_metadata_count_and_primer_remap_are_checked_before_sdk() {
        let mut k = Klv { key: ul(PRIMER), value: vec![255;8], at:0 };
        k.value[4..8].copy_from_slice(&18u32.to_be_bytes());
        assert!(primer_foreign(&k).unwrap_err().contains("allocation"));
        let ul = ul("060e2b34010101010101150200000000");
        k.value = [2u32.to_be_bytes(),18u32.to_be_bytes()].concat();
        for t in [0x3c0au16,0xfffeu16] {
            k.value.extend_from_slice(&t.to_be_bytes()); k.value.extend_from_slice(&ul);
        }
        assert!(primer_foreign(&k).unwrap_err().contains("duplicate"));
        assert!(array16(&[0;7],0).is_err());
        assert!(array16(&[255;24],1).is_err());
        assert!(array16(&[0;8],usize::MAX).is_err());
        assert!(set(Klv{key:[0;16],value:vec![],at:0},&BTreeMap::new()).is_err());
    }

    #[test]
    fn foreign_local_metadata_wrong_scalar_size_and_unmapped_tag_are_rejected() {
        let key=ul("060e2b34025301010d01010101011400");
        let mut map=BTreeMap::new();map.insert(0x1501,0x1501);
        let value=vec![0x15,0x01,0,1,0];
        assert!(set(Klv{key,value:value.clone(),at:0},&map).is_err());
        assert!(set(Klv{key,value,at:0},&BTreeMap::new()).is_err());
    }
}
