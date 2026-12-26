//! Exact, scope-aware portable font/LUT resources. No family resolution,
//! third-party license inference or rewriting opaque effect strings.
use super::*;
use crate::sequence::pins::{self, Kind, Pin as InputPin};
use std::sync::Arc;
const MAX_FILE: usize = 32 << 20;
const MAX_NOTICE: usize = 1 << 20;
const MAX_PINS: usize = 128;
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Notice {
    redistribution_attested: bool,
    path: String,
    sha256: String,
    bytes: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Resource {
    pub(super) pin: InputPin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    notice: Option<Notice>,
}
pub(super) type ManifestRows = BTreeMap<String, Resource>;
fn relative(pin: &InputPin, stored: &str) -> Result<String, String> {
    let ext = Path::new(stored)
        .extension()
        .and_then(|x| x.to_str())
        .ok_or("pinned resource has no suffix")?
        .to_ascii_lowercase();
    pins::portable_name(pin, &ext)
}
fn prior_full_record(p: &Project, path: &str, pin: &InputPin) -> Result<(), String> {
    if let Some(row) = p
        .deps
        .as_ref()
        .and_then(|rows| rows.get(path))
        .filter(|r| r.hash_mode == "full")
    {
        if row.sha256 != pin.sha256 || row.size != pin.bytes {
            return Err(format!(
                "pinned resource '{path}' conflicts with its recorded original resource identity"
            ));
        }
    }
    Ok(())
}
/// A path must already be explicitly pinned in the source project's own
/// registry. In particular, family names and unrecorded same-name files are
/// never observed and silently declared safe during package collection.
pub(super) fn require(p: &Project, stored: &str, kind: Kind, field: &str) -> Result<(), String> {
    if kind == Kind::Font && !deps::font_is_path(stored) {
        return Err(fail(&format!(
            "external font/text source '{field}' without an explicit pinned font file"
        )));
    }
    let resolved = p.resolve(stored);
    let pin = p
        .editorial
        .pinned_sequence_inputs
        .get(stored)
        .or_else(|| p.editorial.pinned_sequence_inputs.get(&resolved))
        .ok_or_else(|| {
            fail(&format!(
                "{} '{field}' without an explicit pinned file",
                if kind == Kind::Font {
                    "external font/text source"
                } else {
                    "external LUT"
                }
            ))
        })?;
    if pin.kind != kind {
        return Err(format!(
            "pinned package dependency kind differs at '{field}'"
        ));
    }
    relative(pin, stored)?;
    prior_full_record(p, stored, pin)?;
    prior_full_record(p, &resolved, pin)?;
    Ok(())
}
/// Installable embedding bits are necessary, NOT sufficient permission to
/// redistribute a standalone font. The collecting caller must explicitly
/// authorize its exact SHA and supply complete license/copyright notice text.
fn validate_font(bytes: &[u8]) -> Result<(), String> {
    use rustybuzz::ttf_parser::{Face, Permissions, Tag};
    if !bytes.starts_with(b"\0\x01\0\0") && !bytes.starts_with(b"OTTO") {
        return Err(
            "portable font must be one TrueType/OpenType sfnt face, not a collection or wrapper"
                .into(),
        );
    }
    let face = Face::parse(bytes, 0).map_err(|e| format!("invalid pinned portable font: {e:?}"))?;
    let embedding_bits = face
        .raw_face()
        .table(Tag::from_bytes(b"OS/2"))
        .and_then(|t| t.get(8..10))
        .map(|b| u16::from_be_bytes([b[0], b[1]]));
    if !matches!(embedding_bits, Some(0 | 0x0100))
        || face.permissions() != Some(Permissions::Installable)
        || !face.is_outline_embedding_allowed()
    {
        return Err("font embedding flags do not permit this installable-outline package profile; retain the original externally".into());
    }
    // Also exercise the exact engine's font parser, not merely the metadata.
    ab_glyph::FontVec::try_from_vec(bytes.to_vec())
        .map_err(|e| format!("invalid engine font face: {e}"))?;
    Ok(())
}
fn check_bytes(bytes: &[u8], blob: &Blob, pin: &InputPin) -> Result<(), String> {
    if pin.sha256 != blob.sha256 || pin.bytes != blob.bytes {
        return Err("pinned package resource content identity mismatch".into());
    }
    match pin.kind {
        Kind::Font => validate_font(bytes),
        Kind::Lut => crate::color::lut::PinnedLut::from_bytes(bytes).map(|_| ()),
    }
}
fn notice_text(bytes: &[u8]) -> Result<(), String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "font license notice must be UTF-8 text")?;
    if text.trim().is_empty() || text.contains('\0') {
        return Err("font license notice is empty or non-text".into());
    }
    Ok(())
}
fn dep(path: &str, pin: &InputPin) -> DepRecord {
    DepRecord {
        kind: if pin.kind == Kind::Font {
            "font"
        } else {
            "lut"
        }
        .into(),
        rel_path: path.into(),
        abs_hint: String::new(),
        size: pin.bytes,
        sha256: pin.sha256.clone(),
        hash_mode: "full".into(),
        mtime: 0,
        status: "ok".into(),
    }
}
fn binding<'a>(
    m: &'a BTreeMap<String, String>,
    base: Option<&Path>,
    path: &str,
) -> Result<&'a String, String> {
    m.get(path)
        .or_else(|| {
            m.get(
                &deps::resolve_path(base, path)
                    .path
                    .to_string_lossy()
                    .into_owned(),
            )
        })
        .ok_or_else(|| format!("unmapped font/LUT resource '{path}' during exact package rebase"))
}
fn effect(
    e: &mut crate::model::Effect,
    m: &BTreeMap<String, String>,
    base: Option<&Path>,
) -> Result<(), String> {
    if e.kind == "lut" {
        if let Some(path) = e.strings.get_mut("path") {
            *path = binding(m, base, path)?.clone();
        }
    }
    Ok(())
}
fn rewrite_clip(
    c: &mut Clip,
    m: &BTreeMap<String, String>,
    base: Option<&Path>,
) -> Result<(), String> {
    crate::guard::check();
    if let Source::Text { font, .. } = &mut c.source {
        *font = binding(m, base, font)?.clone();
    }
    if let Source::Precomp { tracks, .. } = &mut c.source {
        rewrite_tracks(tracks, m, base)?;
    }
    for e in &mut c.effects {
        effect(e, m, base)?;
    }
    if let Some(g) = &mut c.grade_graph {
        for n in g.nodes.values_mut() {
            if let Some(e) = &mut n.effect {
                effect(e, m, base)?;
            }
        }
    }
    Ok(())
}
fn rewrite_tracks(
    ts: &mut [Track],
    m: &BTreeMap<String, String>,
    base: Option<&Path>,
) -> Result<(), String> {
    for c in ts.iter_mut().flat_map(|t| &mut t.clips) {
        rewrite_clip(Arc::make_mut(c), m, base)?;
    }
    Ok(())
}
/// All live authored/materialized, frozen canonical and detached multicam
/// scopes are changed directly. Same local clip IDs across DAGs cannot alias.
fn rebase(
    p: &mut Project,
    m: &BTreeMap<String, String>,
    records: &mut BTreeMap<String, DepRecord>,
) -> Result<(), String> {
    if m.is_empty() {
        return Ok(());
    }
    let base = p.base_dir.clone();
    rewrite_tracks(&mut p.tracks, m, base.as_deref())?;
    for q in p.editorial.sequences.values_mut() {
        rewrite_tracks(&mut Arc::make_mut(q).tracks, m, base.as_deref())?;
    }
    for v in p
        .editorial
        .sequence_versions
        .values_mut()
        .flat_map(|labels| labels.values_mut())
    {
        for q in Arc::make_mut(v).sources.values_mut() {
            rewrite_tracks(&mut Arc::make_mut(q).tracks, m, base.as_deref())?;
        }
    }
    for mc in p.editorial.multicams.values_mut() {
        for c in &mut mc.angles {
            rewrite_clip(c, m, base.as_deref())?;
        }
    }
    let mut registry = BTreeMap::new();
    for (old, pin) in &p.editorial.pinned_sequence_inputs {
        let new = binding(m, base.as_deref(), old)?;
        if registry
            .insert(new.clone(), pin.clone())
            .is_some_and(|prior| prior != *pin)
        {
            return Err("conflicting rebased resource pin".into());
        }
        records.insert(new.clone(), dep(new, pin));
    }
    p.editorial.pinned_sequence_inputs = registry;
    Ok(())
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FontAuthorization {
    font_sha256: String,
    license_path: String,
    redistribution_authorized: bool,
}
fn authorizations(a: &Value) -> Result<BTreeMap<String, String>, String> {
    let Some(value) = a.get("font_licenses") else {
        return Ok(BTreeMap::new());
    };
    let list: Vec<FontAuthorization> = serde_json::from_value(value.clone())
        .map_err(|e| format!("invalid explicit font authorization: {e}"))?;
    if list.len() > MAX_PINS {
        return Err("too many font authorizations".into());
    }
    let mut out = BTreeMap::new();
    for item in list {
        if !hash_ok(&item.font_sha256)
            || !item.redistribution_authorized
            || item.license_path.len() > 4096
            || !Path::new(&item.license_path).is_absolute()
            || out.insert(item.font_sha256, item.license_path).is_some()
        {
            return Err("font authorization requires a unique exact SHA-256, explicit redistribution_authorized=true and absolute supplied license text path".into());
        }
    }
    Ok(out)
}
fn source_path(p: &Project, stored: &str) -> Result<PathBuf, String> {
    let resolved = deps::resolve_path(p.base_dir.as_deref(), stored);
    if resolved.how == deps::How::WindowsStyle {
        return Err("pinned resource original is offline in this path environment".into());
    }
    let canonical = resolved
        .path
        .canonicalize()
        .map_err(|e| format!("pinned resource original '{stored}': {e}"))?;
    if canonical
        .extension()
        .and_then(|x| x.to_str())
        .map(str::to_ascii_lowercase)
        != Path::new(stored)
            .extension()
            .and_then(|x| x.to_str())
            .map(str::to_ascii_lowercase)
    {
        return Err("pinned resource suffix differs from resolved file".into());
    }
    Ok(canonical)
}
fn write_blob(path: &Path, bytes: &[u8], expected: &Blob) -> Result<(), String> {
    let mut out = Output::new(path, expected.bytes)?;
    out.write_all(bytes).map_err(|e| e.to_string())?;
    let actual = out.finish()?;
    if actual.sha256 != expected.sha256 || actual.bytes != expected.bytes {
        return Err("resource copy SHA mismatch".into());
    }
    let (_, reread) = read_bounded(path, bytes.len())?;
    if reread.sha256 != expected.sha256 || reread.bytes != expected.bytes {
        return Err("staged resource reread SHA mismatch".into());
    }
    Ok(())
}
pub(super) fn collect(
    source: &Project,
    copy: &mut Project,
    root: &Path,
    a: &Value,
    records: &mut BTreeMap<String, DepRecord>,
) -> Result<ManifestRows, String> {
    let auth = authorizations(a)?;
    let font_hashes: BTreeSet<_> = source
        .editorial
        .pinned_sequence_inputs
        .values()
        .filter(|p| p.kind == Kind::Font)
        .map(|p| p.sha256.clone())
        .collect();
    if auth.keys().ne(font_hashes.iter()) {
        return Err("package font redistribution requires explicit authorization and supplied license notice for every exact pinned font SHA-256, no extra approvals".into());
    }
    if source.editorial.pinned_sequence_inputs.is_empty() {
        return Ok(BTreeMap::new());
    }
    fs::create_dir(root.join("resources")).map_err(|e| e.to_string())?;
    if !auth.is_empty() {
        fs::create_dir(root.join("licenses")).map_err(|e| e.to_string())?;
    }
    let mut notices = BTreeMap::new();
    for (sha, path) in &auth {
        let path = Path::new(path)
            .canonicalize()
            .map_err(|e| format!("supplied font license '{path}': {e}"))?;
        let (bytes, digest) = read_bounded(&path, MAX_NOTICE)?;
        notice_text(&bytes)?;
        let relative = format!("licenses/{}.txt", digest.sha256);
        let target = root.join(&relative);
        if !target.exists() {
            write_blob(&target, &bytes, &digest)?;
        }
        notices.insert(
            sha.clone(),
            Notice {
                redistribution_attested: true,
                path: relative,
                sha256: digest.sha256,
                bytes: digest.bytes,
            },
        );
    }
    let mut rows = ManifestRows::new();
    let mut map = BTreeMap::new();
    for (stored, pin) in &source.editorial.pinned_sequence_inputs {
        crate::guard::check();
        let native = source_path(source, stored)?;
        prior_full_record(source, stored, pin)?;
        prior_full_record(source, &source.resolve(stored), pin)?;
        prior_full_record(
            source,
            native.to_str().ok_or("non-UTF8 pinned resource path")?,
            pin,
        )?;
        let (bytes, digest) = read_bounded(&native, MAX_FILE)?;
        check_bytes(&bytes, &digest, pin)?;
        let relative = relative(pin, stored)?;
        if let Some(prior) = rows.get(&relative) {
            if prior.pin != *pin {
                return Err("duplicate pinned resource identity mismatch".into());
            }
        } else {
            write_blob(&root.join(&relative), &bytes, &digest)?;
            rows.insert(
                relative.clone(),
                Resource {
                    pin: pin.clone(),
                    notice: notices.get(&pin.sha256).cloned(),
                },
            );
        }
        map.insert(stored.clone(), relative);
    }
    rebase(copy, &map, records)?;
    sync_dir(&root.join("resources"))?;
    if !auth.is_empty() {
        sync_dir(&root.join("licenses"))?;
    }
    Ok(rows)
}
pub(super) fn verify(
    root: &Path,
    p: &Project,
    rows: &ManifestRows,
    required: &mut BTreeMap<String, (String, u64)>,
) -> Result<(), String> {
    if rows.len() > MAX_PINS || p.editorial.pinned_sequence_inputs.keys().ne(rows.keys()) {
        return Err("package pinned resource map does not exactly cover font/LUT registry".into());
    }
    for (relative, row) in rows {
        let pin = &row.pin;
        if p.editorial.pinned_sequence_inputs.get(relative) != Some(pin)
            || !pins::is_portable(relative, pin)
        {
            return Err("noncanonical package pinned resource path or identity".into());
        }
        let record = p
            .deps
            .as_ref()
            .and_then(|d| d.get(relative))
            .ok_or("missing full package resource dependency")?;
        if record.abs_hint != ""
            || record.rel_path != *relative
            || record.hash_mode != "full"
            || record.sha256 != pin.sha256
            || record.size != pin.bytes
        {
            return Err("package full resource dependency identity mismatch".into());
        }
        let path = canonical_member(root, "resources", relative)?;
        let (bytes, actual) = read_bounded(&path, MAX_FILE)?;
        check_bytes(&bytes, &actual, pin)?;
        match (&row.notice,pin.kind){
            (Some(notice),Kind::Font)=>{
                if !notice.redistribution_attested || !hash_ok(&notice.sha256) || notice.bytes==0 || notice.bytes>MAX_NOTICE as u64 || notice.path!=format!("licenses/{}.txt",notice.sha256){return Err("font license notice manifest is malformed or noncanonical".into());}
                let path=canonical_member(root,"licenses",&notice.path)?;let (bytes,actual)=read_bounded(&path,MAX_NOTICE)?;notice_text(&bytes)?;
                if actual.sha256!=notice.sha256 || actual.bytes!=notice.bytes{return Err("font license notice content identity mismatch".into());}
            },(None,Kind::Lut)=>{},_=>return Err("portable font requires complete caller-supplied license notice; LUT has no font notice".into())
        }
        if required
            .insert(relative.clone(), (pin.sha256.clone(), pin.bytes))
            .is_some()
        {
            return Err("duplicated media/resource path".into());
        }
    }
    Ok(())
}
pub(super) fn open(
    root: &Path,
    p: &mut Project,
    rows: &ManifestRows,
    records: &mut BTreeMap<String, DepRecord>,
) -> Result<(), String> {
    let mut map = BTreeMap::new();
    for (relative, row) in rows {
        let native = canonical_member(root, "resources", relative)?;
        let (bytes, actual) = read_bounded(&native, MAX_FILE)?;
        check_bytes(&bytes, &actual, &row.pin)?;
        map.insert(
            relative.clone(),
            native
                .to_str()
                .ok_or("non-UTF8 package resource path")?
                .to_owned(),
        );
    }
    rebase(p, &map, records)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn genuine_font_embedding_restriction_is_never_overridden_by_caller_authorization() {
        let mut font = include_bytes!("../../../tests/fonts/Montserrat-Var.ttf").to_vec();
        validate_font(&font).unwrap();
        let count = u16::from_be_bytes([font[4], font[5]]) as usize;
        let entry = (0..count)
            .map(|i| 12 + 16 * i)
            .find(|i| &font[*i..*i + 4] == b"OS/2")
            .unwrap();
        let offset = u32::from_be_bytes(font[entry + 8..entry + 12].try_into().unwrap()) as usize;
        font[offset + 8..offset + 10].copy_from_slice(&2u16.to_be_bytes());
        assert!(validate_font(&font)
            .unwrap_err()
            .contains("embedding flags"));
    }
}
