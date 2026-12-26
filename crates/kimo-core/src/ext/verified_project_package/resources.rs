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

// Direct resource pinning for normal projects. Collection requires explicit
// pins; importing a sequence solely to create those pins is unnecessary.
type Inputs = BTreeMap<String, (Kind, usize)>;
fn add_input(out: &mut Inputs, path: &str, kind: Kind, field: &str) -> Result<(), String> {
    if kind == Kind::Font && !deps::font_is_path(path) {
        return Err(format!("resource '{field}' is a font family, not an explicit font file path; choose the exact local font file before pinning (no fallback or family guessing)"));
    }
    let ext = Path::new(path)
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(
        (kind, ext.as_str()),
        (Kind::Font, "ttf" | "otf") | (Kind::Lut, "cube")
    ) {
        return Err(format!(
            "resource '{field}' requires an explicit .ttf/.otf or .cube file path in this profile"
        ));
    }
    let v = out.entry(path.to_owned()).or_insert((kind, 0));
    if v.0 != kind {
        return Err(format!("conflicting resource kinds at '{field}'"));
    }
    v.1 =
        v.1.checked_add(1)
            .ok_or("resource reference count overflow")?;
    if out.len() > MAX_PINS {
        return Err("at most 128 distinct explicit font/LUT input paths".into());
    }
    Ok(())
}
fn discover_effect(e: &crate::model::Effect, out: &mut Inputs, owner: &str) -> Result<(), String> {
    if e.kind == "lut" {
        if let Some(path) = e.strings.get("path") {
            if e.strings.contains_key("cube_text") {
                return Err(format!(
                    "ambiguous path and inline LUT at '{owner}/{}'",
                    e.id
                ));
            }
            add_input(out, path, Kind::Lut, &format!("{owner}/{}", e.id))?;
        }
    }
    Ok(())
}
fn discover_clip(
    c: &Clip,
    out: &mut Inputs,
    b: &mut usize,
    depth: usize,
    scope: &str,
) -> Result<(), String> {
    crate::guard::check();
    node_budget(b, 1)?;
    if depth > 32 {
        return Err("resource pin traversal exceeds bounded source nesting".into());
    }
    let scope = format!("{scope}/{}", c.id);
    match &c.source {
        Source::Text { font, .. } => add_input(out, font, Kind::Font, &scope)?,
        Source::Precomp { tracks, .. } => discover_tracks(tracks, out, b, depth + 1, &scope)?,
        _ => {}
    }
    for e in &c.effects {
        discover_effect(e, out, &scope)?;
    }
    if let Some(g) = &c.grade_graph {
        for (id, n) in &g.nodes {
            if let Some(e) = &n.effect {
                discover_effect(e, out, &format!("{scope}/grade/{id}"))?;
            }
        }
    }
    Ok(())
}
fn discover_tracks(
    ts: &[Track],
    out: &mut Inputs,
    b: &mut usize,
    depth: usize,
    scope: &str,
) -> Result<(), String> {
    node_budget(b, ts.len())?;
    for c in ts.iter().flat_map(|t| &t.clips) {
        discover_clip(c, out, b, depth, scope)?;
    }
    Ok(())
}
fn discover(p: &Project) -> Result<Inputs, String> {
    let mut out = Inputs::new();
    let mut b = MAX_NODES;
    discover_tracks(&p.tracks, &mut out, &mut b, 0, "timeline")?;
    for (id, q) in &p.editorial.sequences {
        discover_tracks(&q.tracks, &mut out, &mut b, 0, &format!("source/{id}"))?;
    }
    for (root, labels) in &p.editorial.sequence_versions {
        for (label, v) in labels {
            for (id, q) in &v.sources {
                discover_tracks(
                    &q.tracks,
                    &mut out,
                    &mut b,
                    0,
                    &format!("revision/{root}/{label}/{id}"),
                )?;
            }
        }
    }
    for (id, m) in &p.editorial.multicams {
        for c in &m.angles {
            discover_clip(c, &mut out, &mut b, 0, &format!("multicam/{id}"))?;
        }
    }
    Ok(out)
}
// Recheck the exact observed bytes at the transaction boundary, not only
// metadata stamps. This can detect a same-size/same-mtime replacement that
// occurs after parsing one file while another dependency is being examined.
fn verify_observed(observed: &BTreeMap<String, InputPin>) -> Result<(), String> {
    for (path, pin) in observed {
        crate::guard::check();
        let actual = crate::proxy::fingerprint(Path::new(path))?;
        if actual.sha256 != pin.sha256 || actual.stamp.bytes != pin.bytes {
            return Err(format!("resource '{path}' changed before exact pin transaction; no project changes committed"));
        }
    }
    Ok(())
}
pub(super) fn pin_project(s: &mut Session, a: &Value) -> Result<Value, String> {
    let dry = match a.get("dry_run") {
        None => false,
        Some(v) => v.as_bool().ok_or("dry_run must be a boolean")?,
    };
    let p = &s.project;
    pins::validate(p)?;
    crate::sequence::revisions::validate_persisted(p)?;
    crate::sequence::validate_snapshot(p)?;
    let inputs = discover(p)?;
    let mut map: BTreeMap<String, String> = p
        .editorial
        .pinned_sequence_inputs
        .keys()
        .map(|k| (k.clone(), k.clone()))
        .collect();
    let mut registry = p.editorial.pinned_sequence_inputs.clone();
    let mut observed = BTreeMap::<String, InputPin>::new();
    let mut report = Vec::new();
    let mut changed = false;
    for (stored, (kind, uses)) in inputs {
        crate::guard::check();
        if !Path::new(&stored).is_absolute() && p.base_dir.is_none() {
            return Err(format!("relative resource '{stored}' requires its saved project base; save in its source directory or use an explicit absolute file path"));
        }
        let resolved = p.resolve(&stored);
        let native = source_path(p, &stored)?;
        let canonical = native
            .to_str()
            .ok_or("non-UTF8 resource file path")?
            .to_owned();
        // Check every current stored/resolved/canonical record. A pin is an
        // identity commitment, never an implicit 'accept latest file' action.
        let keys = BTreeSet::from([stored.clone(), resolved.clone(), canonical.clone()]);
        let mut expected = None;
        for key in &keys {
            if let Some(pin) = p.editorial.pinned_sequence_inputs.get(key) {
                if pin.kind != kind || expected.is_some_and(|x: &InputPin| x != pin) {
                    return Err(format!("conflicting existing resource pins for '{stored}'"));
                }
                expected = Some(pin);
            }
        }
        let pin = if let Some(old) = observed.get(&canonical) {
            old.clone()
        } else {
            pins::observe(&canonical, kind, expected)?
        };
        if pin.kind != kind || expected.is_some_and(|old| old != &pin) {
            return Err(format!(
                "existing resource '{stored}' content identity mismatch"
            ));
        }
        let mut recorded = expected.is_some();
        for key in &keys {
            if let Some(row) = p.deps.as_ref().and_then(|d| d.get(key)) {
                if row.hash_mode == "full"
                    && (!hash_ok(&row.sha256) || row.sha256 != pin.sha256 || row.size != pin.bytes)
                {
                    return Err(format!("resource '{stored}' no longer matches its recorded full dependency identity"));
                }
                recorded |= row.hash_mode == "full";
            }
        }
        let matching_record = p
            .deps
            .as_ref()
            .and_then(|d| d.get(&canonical))
            .is_some_and(|d| {
                d.hash_mode == "full"
                    && d.sha256 == pin.sha256
                    && d.size == pin.bytes
                    && d.rel_path == canonical
            });
        if p.editorial.pinned_sequence_inputs.get(&canonical) != Some(&pin)
            || stored != canonical
            || !matching_record
        {
            changed = true;
        }
        for key in keys {
            if registry.contains_key(&key) && key != canonical {
                map.insert(key, canonical.clone());
                changed = true;
            }
        }
        map.insert(stored.clone(), canonical.clone());
        map.insert(canonical.clone(), canonical.clone());
        if registry
            .insert(canonical.clone(), pin.clone())
            .is_some_and(|old| old != pin)
        {
            return Err("conflicting exact resource pin identity".into());
        }
        observed.insert(canonical.clone(), pin.clone());
        report.push(json!({"stored_path":stored,"path":canonical,"references":uses,"kind":pin.kind,"sha256":pin.sha256,"bytes":pin.bytes,"matches_prior_recorded_identity":recorded}));
    }
    // Check exact resulting bounded registry even in dry-run; unused pins
    // retain their old identity/path, no file observation or new dep claim.
    let mut final_registry = BTreeMap::new();
    for (path, pin) in &registry {
        let dest = map
            .get(path)
            .ok_or("resource pin plan has unmapped registry key")?;
        if final_registry
            .insert(dest.clone(), pin.clone())
            .is_some_and(|old| old != *pin)
        {
            return Err("conflicting resulting resource pin registry".into());
        }
    }
    let mut validation = p.clone();
    validation.editorial.pinned_sequence_inputs = final_registry;
    pins::validate(&validation)?;
    let mut result = json!({"dry_run":dry,"resource_bindings":report,"distinct_verified_files":observed.len(),"would_change":changed,"project_changed":false,"note":"Explicit clip/font and .cube references only, including canonical and historical scopes. Full byte validation and binding do not confer font/LUT redistribution permission or package unsupported dependencies."});
    if dry || !changed {
        verify_observed(&observed)?;
        result["no_history"] = json!(true);
        return Ok(result);
    }
    let mut candidate = p.clone();
    candidate.editorial.pinned_sequence_inputs = registry;
    let mut new_records = BTreeMap::new();
    rebase(&mut candidate, &map, &mut new_records)?;
    let records = candidate.deps.get_or_insert_with(BTreeMap::new);
    for (path, record) in new_records {
        if !observed.contains_key(&path) {
            continue;
        }

        // Preserve existing full records for unrelated and prior resources;
        // never replace a full digest with another identity or weaker stamp.
        if let Some(prior) = records.get(&path).filter(|d| d.hash_mode == "full") {
            if prior.sha256 != record.sha256 || prior.size != record.size {
                return Err(format!(
                    "existing full dependency record conflicts with pinned resource '{path}'"
                ));
            }
            if prior.rel_path == path {
                continue;
            }
        }
        records.insert(path, record);
    }
    crate::buildinfo::validate_project_schema(
        &candidate,
        crate::buildinfo::project_schema_version(&candidate),
    )?;
    crate::guard::check_project(&candidate, crate::guard::limits())?;
    verify_observed(&observed)?;
    s.project = candidate;
    s.cache = crate::render::Cache::new();
    s.fcache.clear();
    result["project_changed"] = json!(true);
    Ok(result)
}
