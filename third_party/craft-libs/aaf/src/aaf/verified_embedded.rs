//! Kimo's strict 48 kHz embedded-PCM sound ingest subset. Unlike the permissive
//! interchange reader, no missing descriptor or source-reference fields are
//! defaulted. All references and sample counts come from the actual AAF mobs.
//! Uses the vendored craft-aaf object model under MIT OR Apache-2.0.
use super::{
    ids::{cls, ddef, def, path, pid},
    store::{self, Auid, Obj, Value},
};
use crate::{Error, Result};
use craft_timeline::time::FrameRate;
use std::collections::{BTreeMap, BTreeSet};

pub const RATE: u32 = 48_000;
pub const MAX_AAF_BYTES: usize = 32 << 20;
const MAX_PCM_BYTES: usize = 16 << 20;
const MAX_SOURCES: usize = 256;
const MAX_LANES: usize = 256;
const MAX_EDITS: usize = 2048;
const MAX_GAIN_POINTS: usize = 200_000;
const MAX_SAMPLES: i64 = 86_400 * RATE as i64;
type Mob = [u8; 32];

#[derive(Debug, Clone, PartialEq)]
pub enum EmbeddedGain {
    Constant(f64),
    Curve {
        linear: bool,
        points: Vec<(i64, f64)>,
    },
}
#[derive(Debug, Clone, PartialEq)]
pub struct EmbeddedSource {
    pub file_mob_id: Mob,
    pub file_slot_id: u32,
    pub name: String,
    pub channels: u32,
    pub rate: u32,
    pub bits: u16,
    pub frames: i64,
    pub pcm: Vec<u8>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct EmbeddedEdit {
    pub master_mob_id: Mob,
    pub master_slot_id: u32,
    pub source: usize,
    pub item_index: usize,
    pub record_start: i64,
    pub length: i64,
    pub source_start: i64,
    pub gain: Option<EmbeddedGain>,
    pub name: String,
}
#[derive(Debug, Clone, PartialEq)]
pub struct EmbeddedLane {
    pub slot_id: u32,
    pub physical_track: u32,
    pub name: String,
    pub channels: u32,
    pub record_end: i64,
    pub edits: Vec<EmbeddedEdit>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct EmbeddedSound {
    pub composition_mob_id: Mob,
    pub name: String,
    pub picture_rate: FrameRate,
    pub timecode_start_frames: i64,
    pub timecode_length_frames: i64,
    pub drop_frame: bool,
    pub sources: Vec<EmbeddedSource>,
    pub lanes: Vec<EmbeddedLane>,
    pub sequence_end: i64,
    pub sound_end: i64,
}
fn bad(s: impl Into<String>) -> Error {
    Error::Parse {
        format: "AAF verified embedded sound",
        message: s.into(),
    }
}
fn data<const N: usize>(o: &Obj, p: u16) -> Result<[u8; N]> {
    o.data(p)
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| bad(format!("missing or invalid exact property {p:04x}")))
}
fn i64p(o: &Obj, p: u16) -> Result<i64> {
    Ok(i64::from_le_bytes(data(o, p)?))
}
fn u32p(o: &Obj, p: u16) -> Result<u32> {
    Ok(u32::from_le_bytes(data(o, p)?))
}
fn u16p(o: &Obj, p: u16) -> Result<u16> {
    Ok(u16::from_le_bytes(data(o, p)?))
}
fn rat(o: &Obj, p: u16) -> Result<(i64, i64)> {
    let b = data::<8>(o, p)?;
    let n = i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as i64;
    let d = i32::from_le_bytes([b[4], b[5], b[6], b[7]]) as i64;
    if d <= 0 {
        return Err(bad("invalid exact rational denominator"));
    }
    Ok((n, d))
}
fn rate48(o: &Obj, p: u16) -> Result<()> {
    if rat(o, p)? != (RATE as i64, 1) {
        return Err(bad(
            "strict embedded import requires exact 48000/1 native PCM and sound edit clocks; unsupported rate or phase",
        ));
    }
    Ok(())
}
fn native_rate(o: &Obj, p: u16, native_phase: bool) -> Result<u32> {
    if !native_phase {
        rate48(o, p)?;
        return Ok(RATE);
    }
    match rat(o, p)? {
        (48000, 1) => Ok(48000),
        (96000, 1) => Ok(96000),
        _ => Err(bad(
            "native-phase embedded source requires exact 48000/1 or 96000/1 native rate",
        )),
    }
}
fn count(o: &Obj, p: u16) -> Result<i64> {
    let n = i64p(o, p)?;
    if !(0..=MAX_SAMPLES).contains(&n) {
        return Err(bad("invalid or oversized sample extent"));
    }
    Ok(n)
}
fn positive(o: &Obj, p: u16) -> Result<i64> {
    let n = count(o, p)?;
    if n == 0 {
        return Err(bad("zero-length sound component"));
    }
    Ok(n)
}
fn obj(o: &Obj, p: u16) -> Result<&Obj> {
    o.strong(p)
        .ok_or_else(|| bad(format!("missing strong property {p:04x}")))
}
fn vec(o: &Obj, p: u16, set_allowed: bool) -> Result<&[Obj]> {
    match o.get(p) {
        // Content and definition collections must be actual identity-indexed
        // sets, never vectors masquerading as a dictionary or Mob map.
        Some(Value::StrongVec(v)) if !set_allowed || p == pid::PARAMETERS => Ok(v),
        Some(Value::StrongSet(v, key)) if set_allowed => {
            let valid = match p {
                pid::MOBS => *key == pid::MOB_ID,
                pid::ESSENCE_DATA => *key == pid::ESSENCE_MOB_ID,
                pid::PARAMETERS => matches!(*key, pid::IDENTIFICATION | pid::PARAMETER_DEFINITION),
                _ => *key == pid::IDENTIFICATION,
            };
            if !valid {
                return Err(bad(format!(
                    "invalid identity-indexed object collection {p:04x}"
                )));
            }
            Ok(v)
        }
        _ => Err(bad(format!("missing or invalid object collection {p:04x}"))),
    }
}
fn exact_name(o: &Obj, p: u16) -> Result<String> {
    let b = o.data(p).ok_or_else(|| bad("missing named AAF object"))?;
    if b.len() < 2 || b.len() > 4098 || b.len() % 2 != 0 || !b.ends_with(&[0, 0]) {
        return Err(bad("invalid bounded AAF name"));
    }
    let units = b[..b.len() - 2]
        .chunks_exact(2)
        .map(|a| u16::from_le_bytes([a[0], a[1]]))
        .collect::<Vec<_>>();
    let s = String::from_utf16(&units).map_err(|_| bad("malformed UTF16 AAF name"))?;
    if s.trim().is_empty() || s.chars().any(char::is_control) {
        return Err(bad("empty/control-character AAF name"));
    }
    Ok(s)
}
fn weak(o: &Obj, p: u16, expected_path: &[u16]) -> Result<Auid> {
    match o.get(p) {
        Some(Value::Weak(path, key_pid, key))
            if path == expected_path && *key_pid == pid::IDENTIFICATION =>
        {
            key.as_slice()
                .try_into()
                .map_err(|_| bad("invalid weak AUID reference"))
        }
        _ => Err(bad("invalid weak reference target path or key")),
    }
}
fn weak_def(
    o: &Obj,
    p: u16,
    expected_path: &[u16],
    expected_cls: Auid,
    dict: &Obj,
) -> Result<Auid> {
    let k = weak(o, p, expected_path)?;
    let field = *expected_path
        .last()
        .ok_or_else(|| bad("empty dictionary path"))?;
    let mut found = vec(dict, field, true)?
        .iter()
        .filter(|d| d.class == expected_cls && d.data(pid::IDENTIFICATION) == Some(k.as_slice()));
    if found.next().is_none() || found.next().is_some() {
        return Err(bad("unresolved or ambiguous AAF dictionary definition"));
    }
    Ok(k)
}
fn is_sound(o: &Obj, dict: &Obj) -> Result<()> {
    let d = weak_def(
        o,
        pid::DATA_DEFINITION,
        &path::DATA_DEFS,
        cls::DATA_DEFINITION,
        dict,
    )?;
    if d != ddef::SOUND && d != ddef::LEGACY_SOUND {
        return Err(bad("non-sound AAF component"));
    }
    Ok(())
}
fn allow(o: &Obj, fields: &[u16], what: &str) -> Result<()> {
    if let Some((p, _)) = o.props.iter().find(|(p, _)| !fields.contains(p)) {
        return Err(bad(format!("unsupported {what} property {p:04x}")));
    }
    Ok(())
}
fn slot(o: &Obj) -> Result<&Obj> {
    if o.class != cls::TIMELINE_MOB_SLOT
        || i64p(o, pid::ORIGIN)? != 0
        || u32p(o, pid::SLOT_ID)? == 0
    {
        return Err(bad(
            "strict embedded AAF requires zero-origin timeline slots with explicit IDs",
        ));
    }
    obj(o, pid::SEGMENT)
}
fn one_slot(o: &Obj) -> Result<&Obj> {
    let v = vec(o, pid::SLOTS, false)?;
    if v.len() != 1 {
        return Err(bad(
            "embedded AAF source/master needs exactly one whole-file sound slot",
        ));
    }
    Ok(&v[0])
}
fn source_ref(o: &Obj, dict: &Obj) -> Result<(Mob, u32, i64, i64)> {
    if o.class != cls::SOURCE_CLIP {
        return Err(bad("expected explicit SourceClip reference"));
    }
    is_sound(o, dict)?;
    allow(
        o,
        &[
            pid::DATA_DEFINITION,
            pid::LENGTH,
            pid::SOURCE_ID,
            pid::SOURCE_MOB_SLOT_ID,
            pid::START_TIME,
            pid::COMPONENT_USER_COMMENTS,
        ],
        "SourceClip",
    )?;
    Ok((
        data(o, pid::SOURCE_ID)?,
        u32p(o, pid::SOURCE_MOB_SLOT_ID)?,
        count(o, pid::START_TIME)?,
        positive(o, pid::LENGTH)?,
    ))
}
fn clip_name(o: &Obj, fallback: &str) -> Result<String> {
    if o.get(pid::COMPONENT_USER_COMMENTS).is_none() {
        return Ok(fallback.to_owned());
    }
    let tags = vec(o, pid::COMPONENT_USER_COMMENTS, false)?;
    let mut out = None;
    for tag in tags {
        if tag.class != cls::TAGGED_VALUE {
            return Err(bad("unsupported SourceClip annotation"));
        }
        let name = exact_name(tag, pid::TAG_NAME)?;
        if name != "Clip Name" || out.is_some() {
            return Err(bad("unsupported or duplicate SourceClip metadata"));
        }
        let b = tag
            .data(pid::TAG_VALUE)
            .ok_or_else(|| bad("missing clip name tag"))?;
        if b.len() < 19 || b[0] != b'L' || b[1..17] != def::TYPE_STRING {
            return Err(bad("unsupported Clip Name tag encoding"));
        }
        let t = Obj::new(cls::TAGGED_VALUE).data_prop(pid::TAG_NAME, b[17..].to_vec());
        out = Some(exact_name(&t, pid::TAG_NAME)?);
    }
    Ok(out.unwrap_or_else(|| fallback.to_owned()))
}
fn gain_value(o: &Obj, p: u16) -> Result<f64> {
    let b = data::<25>(o, p)?;
    if b[0] != b'L' || b[1..17] != def::TYPE_RATIONAL {
        return Err(bad(
            "gain must be explicitly typed little-endian rational amplitude",
        ));
    }
    let n = i32::from_le_bytes([b[17], b[18], b[19], b[20]]) as i64;
    let d = i32::from_le_bytes([b[21], b[22], b[23], b[24]]) as i64;
    if d <= 0 || n < 0 || n > 4 * d || n * 65536 % d != 0 {
        return Err(bad(
            "gain amplitude is outside exact editable 0..4 / 65536 lattice",
        ));
    }
    Ok((n * 65536 / d) as f64 / 65536.)
}
fn gain_definition(dict: &Obj, operation: Auid) -> Result<()> {
    // The standard UID is not a license to ignore contradictory dictionary
    // semantics. Validate optional declarations whenever present; historical
    // Kimo documents without a ParameterDefinition Type still carry an
    // explicit typed Rational in every actual amplitude property.
    let mut ops = vec(dict, pid::OPERATION_DEFINITIONS, true)?
        .iter()
        .filter(|d| {
            d.class == cls::OPERATION_DEFINITION
                && d.data(pid::IDENTIFICATION) == Some(operation.as_slice())
        });
    let d = ops
        .next()
        .ok_or_else(|| bad("missing actual gain dictionary definition"))?;
    if ops.next().is_some() {
        return Err(bad("ambiguous gain dictionary definition"));
    }
    if d.get(pid::OPDEF_IS_TIME_WARP).is_some() && data::<1>(d, pid::OPDEF_IS_TIME_WARP)? != [0] {
        return Err(bad(
            "gain operation dictionary declares unsupported timewarp",
        ));
    }
    if d.get(pid::OPDEF_NUMBER_INPUTS).is_some() && u32p(d, pid::OPDEF_NUMBER_INPUTS)? != 1 {
        return Err(bad(
            "gain operation dictionary declares other than one input",
        ));
    }
    if d.get(pid::OPDEF_DATA_DEFINITION).is_some() {
        let k = weak_def(
            d,
            pid::OPDEF_DATA_DEFINITION,
            &path::DATA_DEFS,
            cls::DATA_DEFINITION,
            dict,
        )?;
        if k != ddef::SOUND && k != ddef::LEGACY_SOUND {
            return Err(bad(
                "gain operation dictionary declares non-sound data definition",
            ));
        }
    }
    if let Some(v) = d.get(pid::OPDEF_PARAMETERS_DEFINED) {
        if !matches!(v,Value::WeakVec(p,k,keys) if p.as_slice()==path::PARAMETER_DEFS && *k==pid::IDENTIFICATION && keys.len()==1 && keys[0]==def::PARAM_AMPLITUDE)
        {
            return Err(bad(
                "gain operation dictionary declares non-Amplitude parameters",
            ));
        }
    }
    let mut params = vec(dict, pid::PARAMETER_DEFINITIONS, true)?
        .iter()
        .filter(|p| {
            p.class == cls::PARAMETER_DEFINITION
                && p.data(pid::IDENTIFICATION) == Some(def::PARAM_AMPLITUDE.as_slice())
        });
    let p = params
        .next()
        .ok_or_else(|| bad("missing Amplitude parameter definition"))?;
    if params.next().is_some() {
        return Err(bad("ambiguous Amplitude parameter definition"));
    }
    if let Some(v) = p.get(pid::PARAMDEF_TYPE) {
        if !matches!(v,Value::Weak(p,k,key) if p.as_slice()==[pid::ROOT_META_DICTIONARY,pid::META_TYPE_DEFINITIONS] && *k==pid::META_IDENTIFICATION && key.as_slice()==def::TYPE_RATIONAL)
        {
            return Err(bad(
                "gain Amplitude parameter definition declares non-Rational type",
            ));
        }
    }
    Ok(())
}
fn gain_group<'a>(o: &'a Obj, dict: &Obj, points: &mut usize) -> Result<(&'a Obj, EmbeddedGain)> {
    is_sound(o, dict)?;
    allow(
        o,
        &[
            pid::DATA_DEFINITION,
            pid::LENGTH,
            pid::OPERATION,
            pid::INPUT_SEGMENTS,
            pid::PARAMETERS,
        ],
        "audio gain group",
    )?;
    let operation = weak_def(
        o,
        pid::OPERATION,
        &path::OPERATION_DEFS,
        cls::OPERATION_DEFINITION,
        dict,
    )?;
    if operation != def::MONO_AUDIO_GAIN
        && !(operation == def::MONO_AUDIO_PAN && super::read::legacy_gain_definition(dict))
    {
        return Err(bad(
            "unsupported sound operation; genuine MonoAudioPan is not gain",
        ));
    }
    gain_definition(dict, operation)?;
    let inputs = vec(o, pid::INPUT_SEGMENTS, false)?;
    let pars = vec(o, pid::PARAMETERS, true)?;
    if inputs.len() != 1 || pars.len() != 1 || inputs[0].class != cls::SOURCE_CLIP {
        return Err(bad("gain needs one SourceClip and one amplitude parameter"));
    }
    let n = positive(o, pid::LENGTH)?;
    if positive(&inputs[0], pid::LENGTH)? != n {
        return Err(bad("gain group/SourceClip length disagreement"));
    }
    let p = &pars[0];
    if data::<16>(p, pid::PARAMETER_DEFINITION)? != def::PARAM_AMPLITUDE {
        return Err(bad("unsupported audio gain parameter"));
    }
    let g = match p.class {
        cls::CONSTANT_VALUE => {
            allow(
                p,
                &[pid::PARAMETER_DEFINITION, pid::CONSTANT_VALUE],
                "constant gain",
            )?;
            EmbeddedGain::Constant(gain_value(p, pid::CONSTANT_VALUE)?)
        }
        cls::VARYING_VALUE => {
            allow(
                p,
                &[
                    pid::PARAMETER_DEFINITION,
                    pid::INTERPOLATION,
                    pid::POINT_LIST,
                ],
                "varying gain",
            )?;
            let interp = weak_def(
                p,
                pid::INTERPOLATION,
                &path::INTERPOLATION_DEFS,
                cls::INTERPOLATION_DEFINITION,
                dict,
            )?;
            if interp != def::INTERP_LINEAR && interp != def::INTERP_CONSTANT {
                return Err(bad("unsupported audio gain interpolation"));
            }
            let ps = vec(p, pid::POINT_LIST, false)?;
            if !(2..=4096).contains(&ps.len()) {
                return Err(bad("varying gain needs bounded explicit endpoints"));
            }
            *points = points
                .checked_add(ps.len())
                .filter(|n| *n <= MAX_GAIN_POINTS)
                .ok_or_else(|| bad("AAF gain point limit"))?;
            let mut keys = Vec::with_capacity(ps.len());
            for cp in ps {
                if cp.class != cls::CONTROL_POINT {
                    return Err(bad("invalid gain point"));
                }
                allow(
                    cp,
                    &[pid::CP_TIME, pid::CP_VALUE, pid::CP_EDIT_HINT],
                    "gain control point",
                )?;
                if cp.get(pid::CP_EDIT_HINT).is_some() && data::<1>(cp, pid::CP_EDIT_HINT)? != [0] {
                    return Err(bad("unsupported gain point edit hint"));
                }
                let (num, den) = rat(cp, pid::CP_TIME)?;
                if num < 0 || num > den {
                    return Err(bad("gain point time outside clip"));
                }
                let prod = i128::from(num) * i128::from(n);
                if prod % i128::from(den) != 0 {
                    return Err(bad("gain point not on exact 48k sample lattice"));
                }
                let t = (prod / i128::from(den)) as i64;
                if keys.last().is_some_and(|(prev, _)| *prev >= t) {
                    return Err(bad("unordered or duplicate gain points"));
                }
                keys.push((t, gain_value(cp, pid::CP_VALUE)?));
            }
            if keys[0].0 != 0 || keys.last().map(|p| p.0) != Some(n) {
                return Err(bad("varying gain must include both exact clip endpoints"));
            }
            EmbeddedGain::Curve {
                linear: interp == def::INTERP_LINEAR,
                points: keys,
            }
        }
        _ => return Err(bad("unsupported audio gain parameter class")),
    };
    Ok((&inputs[0], g))
}
fn pcm_source(m: &Obj, e: &Obj, dict: &Obj, id: Mob, native_phase: bool) -> Result<EmbeddedSource> {
    if e.class != cls::ESSENCE_DATA {
        return Err(bad("invalid EssenceData class"));
    }
    allow(
        e,
        &[pid::ESSENCE_MOB_ID, pid::ESSENCE_STREAM],
        "EssenceData",
    )?;
    let d = obj(m, pid::ESSENCE_DESCRIPTION)?;
    if d.class != cls::PCM_DESCRIPTOR {
        return Err(bad("embedded essence must have explicit PCMDescriptor"));
    }
    if d.get(pid::LOCATOR).is_some() {
        return Err(bad("linked/mixed AAF media not accepted"));
    }
    allow(
        d,
        &[
            pid::SAMPLE_RATE,
            pid::FILE_LENGTH,
            pid::CONTAINER_FORMAT,
            pid::AUDIO_SAMPLING_RATE,
            pid::CHANNELS,
            pid::QUANTIZATION_BITS,
            pid::AVERAGE_BPS,
            pid::BLOCK_ALIGN,
            pid::LOCKED,
        ],
        "PCM descriptor",
    )?;
    if d.get(pid::CONTAINER_FORMAT).is_some()
        && weak_def(
            d,
            pid::CONTAINER_FORMAT,
            &path::CONTAINER_DEFS,
            cls::CONTAINER_DEFINITION,
            dict,
        )? != def::CONTAINER_AAF
    {
        return Err(bad("unsupported declared PCM container"));
    }
    if d.get(pid::LOCKED).is_some() && data::<1>(d, pid::LOCKED)? != [1] {
        return Err(bad("unlocked PCM source clock unsupported"));
    }
    let rate = native_rate(d, pid::SAMPLE_RATE, native_phase)?;
    if native_rate(d, pid::AUDIO_SAMPLING_RATE, native_phase)? != rate {
        return Err(bad(
            "native PCM descriptor sample and audio sampling clocks disagree",
        ));
    }
    let frames = positive(d, pid::FILE_LENGTH)?;
    let channels = u32p(d, pid::CHANNELS)?;
    let bits = u32p(d, pid::QUANTIZATION_BITS)?;
    if !matches!(channels, 1 | 2) || !matches!(bits, 16 | 24 | 32) {
        return Err(bad(
            "strict embedded source needs mono/stereo integer PCM16/24/32",
        ));
    }
    let block = channels * (bits / 8);
    if u32::from(u16p(d, pid::BLOCK_ALIGN)?) != block || u32p(d, pid::AVERAGE_BPS)? != rate * block
    {
        return Err(bad("PCMDescriptor block alignment or byte rate mismatch"));
    }
    let pcm = match e.get(pid::ESSENCE_STREAM) {
        Some(Value::Stream(b, order)) if matches!(*order, b'U' | b'L') => b,
        _ => {
            return Err(bad(
                "missing raw little-endian/opaque embedded PCM stream; big-endian or external essence refused",
            ));
        }
    };
    if frames as u64 * block as u64 != pcm.len() as u64 || pcm.len() > MAX_PCM_BYTES {
        return Err(bad(
            "PCMDescriptor native length does not equal complete raw EssenceData byte count",
        ));
    }
    let s = one_slot(m)?;
    let seg = slot(s)?;
    if native_rate(s, pid::EDIT_RATE, native_phase)? != rate {
        return Err(bad(
            "native file SourceMob slot edit clock differs from PCM descriptor",
        ));
    }
    let (mr, sl, st, n) = source_ref(seg, dict)?;
    if mr != [0; 32] || sl != 0 || st != 0 || n != frames {
        return Err(bad(
            "file source must be a full, zero-origin raw recording without a physical source reference",
        ));
    }
    Ok(EmbeddedSource {
        file_mob_id: id,
        file_slot_id: u32p(s, pid::SLOT_ID)?,
        name: exact_name(m, pid::MOB_NAME)?,
        channels,
        rate,
        bits: bits as u16,
        frames,
        pcm: pcm.clone(),
    })
}
struct Master {
    slot: u32,
    source: usize,
    name: String,
}

/// Parse only the explicitly supported sound-post subset. No legacy reader
/// heuristics, implicit rounding, missing locators, or synthesized gaps.
pub fn read(bytes: &[u8]) -> Result<EmbeddedSound> {
    read_profile(bytes, false)
}
/// Opt-in mixed 48k/96k source clocks. Composition record units stay 48k;
/// SourceClip start is in its referenced MasterMob's native edit units.
pub fn read_native_phase(bytes: &[u8]) -> Result<EmbeddedSound> {
    read_profile(bytes, true)
}
fn read_profile(bytes: &[u8], native_phase: bool) -> Result<EmbeddedSound> {
    if bytes.is_empty() || bytes.len() > MAX_AAF_BYTES {
        return Err(bad("AAF source exceeds bounded 32 MiB input"));
    }
    let root = store::read_verified(bytes).map_err(bad)?;
    let header = obj(&root, pid::ROOT_HEADER)?;
    let content = obj(header, pid::CONTENT)?;
    let dict = obj(header, pid::DICTIONARY)?;
    if content.class != cls::CONTENT_STORAGE || dict.class != cls::DICTIONARY {
        return Err(bad("invalid AAF content/dictionary class"));
    }
    let ms = vec(content, pid::MOBS, true)?;
    if ms.len() > MAX_SOURCES * 2 + 1 {
        return Err(bad("AAF Mob count exceeds bounded profile"));
    }
    let mut mobs = BTreeMap::new();
    let mut comp = None;
    for m in ms {
        let id = data::<32>(m, pid::MOB_ID)?;
        if id == [0; 32] || mobs.insert(id, m).is_some() {
            return Err(bad("duplicate or null MobID"));
        }
        match m.class {
            cls::COMPOSITION_MOB => {
                if comp.replace((id, m)).is_some() {
                    return Err(bad("strict transfer needs one flat sound composition"));
                }
            }
            cls::MASTER_MOB | cls::SOURCE_MOB => {}
            _ => return Err(bad("unsupported AAF Mob type")),
        }
    }
    let (comp_id, c) = comp.ok_or_else(|| bad("missing sound composition"))?;
    let es = vec(content, pid::ESSENCE_DATA, true)?;
    if es.is_empty() || es.len() > MAX_SOURCES {
        return Err(bad("missing or oversized embedded EssenceData set"));
    }
    let mut essence = BTreeMap::new();
    for e in es {
        let id = data::<32>(e, pid::ESSENCE_MOB_ID)?;
        if essence.insert(id, e).is_some() {
            return Err(bad("duplicate EssenceData MobID"));
        }
    }
    let mut sources = Vec::new();
    let mut source_ids = BTreeMap::new();
    let mut total = 0usize;
    for (id, m) in &mobs {
        if m.class == cls::SOURCE_MOB {
            let e = essence
                .get(id)
                .ok_or_else(|| bad("linked or missing raw EssenceData source"))?;
            let s = pcm_source(m, e, dict, *id, native_phase)?;
            total = total
                .checked_add(s.pcm.len())
                .filter(|n| *n <= MAX_PCM_BYTES)
                .ok_or_else(|| bad("embedded PCM aggregate exceeds 16 MiB"))?;
            source_ids.insert(*id, sources.len());
            sources.push(s);
        }
    }
    if sources.len() != essence.len() {
        return Err(bad("unused or dangling EssenceData source"));
    }
    let mut masters = BTreeMap::new();
    for (id, m) in &mobs {
        if m.class == cls::MASTER_MOB {
            let s = one_slot(m)?;
            let seg = slot(s)?;
            let master_rate = native_rate(s, pid::EDIT_RATE, native_phase)?;
            let (mid, sl, st, n) = source_ref(seg, dict)?;
            let index = *source_ids
                .get(&mid)
                .ok_or_else(|| bad("dangling/unsupported MasterMob source"))?;
            let file = &sources[index];
            if master_rate != file.rate || st != 0 || n != file.frames || sl != file.file_slot_id {
                return Err(bad(
                    "master source reference must address the entire verified native PCM file slot",
                ));
            }
            masters.insert(
                *id,
                Master {
                    slot: u32p(s, pid::SLOT_ID)?,
                    source: index,
                    name: exact_name(m, pid::MOB_NAME)?,
                },
            );
        }
    }
    let mut lanes = Vec::new();
    let mut used = BTreeSet::new();
    let mut used_masters = BTreeSet::new();
    let mut slot_ids = BTreeSet::new();
    let mut track_ids = BTreeSet::new();
    let mut timecode = None;
    let mut points = 0usize;
    let mut edits = 0usize;
    let mut sequence_end = 0i64;
    let mut sound_end = 0i64;
    let slots = vec(c, pid::SLOTS, false)?;
    if slots.is_empty() || slots.len() > MAX_LANES + 1 {
        return Err(bad("composition slot count limit"));
    }
    for s in slots {
        let seg = slot(s)?;
        let sid = u32p(s, pid::SLOT_ID)?;
        if !slot_ids.insert(sid) {
            return Err(bad("duplicate composition slot ID"));
        }
        if seg.class == cls::TIMECODE {
            let k = weak_def(
                seg,
                pid::DATA_DEFINITION,
                &path::DATA_DEFS,
                cls::DATA_DEFINITION,
                dict,
            )?;
            if k != ddef::TIMECODE && k != ddef::LEGACY_TIMECODE {
                return Err(bad("non-timecode Timecode segment"));
            }
            allow(
                seg,
                &[
                    pid::DATA_DEFINITION,
                    pid::LENGTH,
                    pid::TC_START,
                    pid::TC_FPS,
                    pid::TC_DROP,
                ],
                "timecode",
            )?;
            let rr = rat(s, pid::EDIT_RATE)?;
            let r = FrameRate::new(rr.0, rr.1);
            let n = positive(seg, pid::LENGTH)?;
            let st = count(seg, pid::TC_START)?;
            let drop = data::<1>(seg, pid::TC_DROP)?[0];
            if !FrameRate::COMMON.contains(&r)
                || rr != (r.num, r.den)
                || u16p(seg, pid::TC_FPS)? as i64 != r.timecode_base()
                || drop > 1
                || (drop == 1 && !matches!(r, FrameRate::FPS_29_97 | FrameRate::FPS_59_94))
                || timecode.replace((r, st, n, drop == 1)).is_some()
            {
                return Err(bad("invalid/duplicate exact picture timecode declaration"));
            }
            continue;
        }
        if seg.class != cls::SEQUENCE {
            return Err(bad(
                "only flat sound Sequence and one Timecode slot are supported; picture/markers/nested unsupported",
            ));
        }
        is_sound(seg, dict)?;
        rate48(s, pid::EDIT_RATE)?;
        allow(
            seg,
            &[pid::DATA_DEFINITION, pid::LENGTH, pid::COMPONENTS],
            "sound sequence",
        )?;
        let physical = u32p(s, pid::PHYSICAL_TRACK_NUMBER)?;
        if physical == 0 || !track_ids.insert(physical) {
            return Err(bad(
                "missing/duplicate explicit physical sound track number",
            ));
        }
        let mut lane = EmbeddedLane {
            slot_id: sid,
            physical_track: physical,
            name: exact_name(s, pid::SLOT_NAME)?,
            channels: 0,
            record_end: 0,
            edits: vec![],
        };
        for (i, item) in vec(seg, pid::COMPONENTS, false)?.iter().enumerate() {
            let len = positive(item, pid::LENGTH)?;
            let start = lane.record_end;
            lane.record_end = start
                .checked_add(len)
                .filter(|n| *n <= MAX_SAMPLES)
                .ok_or_else(|| bad("record sequence sample extent overflow"))?;
            is_sound(item, dict)?;
            if item.class == cls::FILLER {
                allow(item, &[pid::DATA_DEFINITION, pid::LENGTH], "sound filler")?;
                continue;
            }
            let (sc, gain) = if item.class == cls::OPERATION_GROUP {
                let (sc, g) = gain_group(item, dict, &mut points)?;
                (sc, Some(g))
            } else {
                (item, None)
            };
            let (mid, sl, src, n) = source_ref(sc, dict)?;
            let master = masters
                .get(&mid)
                .ok_or_else(|| bad("missing/dangling MasterMob reference"))?;
            let file = &sources[master.source];
            let native_count = n
                .checked_mul(i64::from(file.rate / RATE))
                .ok_or_else(|| bad("embedded native edit extent overflow"))?;
            if sl != master.slot
                || n != len
                || src
                    .checked_add(native_count)
                    .is_none_or(|e| e > file.frames)
            {
                return Err(bad(
                    "source clip exceeds verified raw PCM or refers to wrong slot",
                ));
            }
            if lane.channels == 0 {
                lane.channels = file.channels;
            }
            if lane.channels != file.channels {
                return Err(bad("mixed channel geometry in one sound lane"));
            }
            used.insert(master.source);
            used_masters.insert(mid);
            edits += 1;
            if edits > MAX_EDITS {
                return Err(bad("embedded sound edit limit"));
            }
            sound_end = sound_end.max(lane.record_end);
            lane.edits.push(EmbeddedEdit {
                master_mob_id: mid,
                master_slot_id: sl,
                source: master.source,
                item_index: i,
                record_start: start,
                length: n,
                source_start: src,
                gain,
                name: clip_name(sc, &master.name)?,
            });
        }
        if lane.edits.is_empty() || lane.record_end != positive(seg, pid::LENGTH)? {
            return Err(bad("empty lane or inconsistent declared Sequence length"));
        }
        sequence_end = sequence_end.max(lane.record_end);
        lanes.push(lane);
    }
    // All lanes preserve exact relative filler/tail extents. A different
    // lane end would be silently extended by ordinary Kimo AAF re-export;
    // this profile refuses it instead of fabricating trailing per-lane filler.
    if lanes.is_empty()
        || lanes.iter().any(|l| l.record_end != sequence_end)
        || used.len() != sources.len()
        || used_masters.len() != masters.len()
    {
        return Err(bad(
            "unequal lane extent or unreferenced source/master in verified embedded AAF",
        ));
    }
    let (picture_rate, timecode_start_frames, timecode_length_frames, drop_frame) =
        timecode.ok_or_else(|| bad("explicit picture timecode slot required"))?;
    let num = i128::from(sequence_end) * i128::from(picture_rate.num);
    let den = i128::from(RATE) * i128::from(picture_rate.den);
    let floor = num / den;
    let ceil = (num + den - 1) / den;
    if i128::from(timecode_length_frames) < floor || i128::from(timecode_length_frames) > ceil {
        return Err(bad("timecode extent disagrees with exact sound clock"));
    }
    Ok(EmbeddedSound {
        composition_mob_id: comp_id,
        name: exact_name(c, pid::MOB_NAME)?,
        picture_rate,
        timecode_start_frames,
        timecode_length_frames,
        drop_frame,
        sources,
        lanes,
        sequence_end,
        sound_end,
    })
}
