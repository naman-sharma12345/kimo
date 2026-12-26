//! Immutable file inputs for imported reusable title/color templates.
//! No path-only font fallback or stat-only LUT cache may override these bytes.
use crate::{color::lut::PinnedLut, deps::RefKind, model::Project};
use serde::{Deserialize, Serialize};
use std::{cell::RefCell, collections::BTreeMap, io::Read, path::Path, sync::Arc};

const MAX_FILE: u64 = 32 << 20;
const MAX_TOTAL: u64 = 128 << 20;
const MAX_PINS: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Font,
    Lut,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pin {
    pub kind: Kind,
    pub sha256: String,
    pub bytes: u64,
}
pub type Registry = BTreeMap<String, Pin>;

/// Portable package pins use only a fixed content-addressed relative name;
/// arbitrary relative keys are still refused. Existing absolute pins retain
/// their original behavior.
pub(crate) fn portable_name(pin: &Pin, extension: &str) -> Result<String, String> {
    if !matches!(
        (pin.kind, extension),
        (Kind::Font, "ttf" | "otf") | (Kind::Lut, "cube")
    ) {
        return Err("unsupported portable pinned font/LUT suffix".into());
    }
    Ok(format!("resources/{}.{}", pin.sha256, extension))
}
pub(crate) fn is_portable(path: &str, pin: &Pin) -> bool {
    Path::new(path)
        .extension()
        .and_then(|v| v.to_str())
        .and_then(|ext| portable_name(pin, ext).ok())
        .is_some_and(|want| want == path)
}
pub(crate) fn has_portable(p: &Project) -> bool {
    p.editorial
        .pinned_sequence_inputs
        .iter()
        .any(|(path, pin)| is_portable(path, pin))
}

pub(crate) fn validate(p: &Project) -> Result<(), String> {
    let pins = &p.editorial.pinned_sequence_inputs;
    if pins.len() > MAX_PINS {
        return Err("at most 128 pinned sequence dependencies".into());
    }
    let mut total = 0u64;
    for (path, pin) in pins {
        let b = path.as_bytes();
        let absolute = Path::new(path).is_absolute()
            || path.starts_with('/')
            || path.starts_with("\\\\")
            || (b.len() >= 3
                && b[0].is_ascii_alphabetic()
                && b[1] == b':'
                && (b[2] == b'/' || b[2] == b'\\'));
        let portable = is_portable(path, pin);
        if (!absolute && !portable)
            || path.len() > 4096
            || pin.bytes == 0
            || pin.bytes > MAX_FILE
            || pin.sha256.len() != 64
            || !pin
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(format!("invalid pinned sequence dependency '{path}'"));
        }
        if portable
            && !p
                .deps
                .as_ref()
                .and_then(|rows| rows.get(path))
                .is_some_and(|row| {
                    row.hash_mode == "full"
                        && row.sha256 == pin.sha256
                        && row.size == pin.bytes
                        && row.rel_path == *path
                })
        {
            return Err(format!("portable pinned sequence dependency '{path}' lacks matching full dependency record"));
        }
        total = total
            .checked_add(pin.bytes)
            .ok_or("sequence pin byte count overflow")?;
    }
    if total > MAX_TOTAL {
        return Err("pinned sequence dependency total exceeds 128 MiB".into());
    }
    Ok(())
}

#[derive(Clone)]
enum Content {
    Font(Arc<Vec<u8>>),
    Lut(Arc<PinnedLut>),
}
#[derive(Clone)]
struct Loaded {
    pin: Pin,
    content: Content,
}
#[derive(Clone, Default)]
pub(crate) struct Prepared {
    files: BTreeMap<String, Loaded>,
    aliases: BTreeMap<String, String>,
}

fn read(path: &str, kind: Kind, expected: Option<&Pin>) -> Result<Loaded, String> {
    let stamp = crate::proxy::stamp(Path::new(path))?;
    if stamp.bytes == 0 || stamp.bytes > MAX_FILE {
        return Err(format!(
            "pinned dependency '{path}' requires a nonempty file <=32 MiB"
        ));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|e| format!("pinned dependency '{path}': {e}"))?
        .take(MAX_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    crate::guard::check();
    if bytes.len() as u64 != stamp.bytes || crate::proxy::stamp(Path::new(path))? != stamp {
        return Err(format!("pinned dependency '{path}' changed while reading"));
    }
    let pin = Pin {
        kind,
        sha256: crate::deps::sha256_hex(&bytes),
        bytes: bytes.len() as u64,
    };
    if expected.is_some_and(|x| x != &pin) {
        return Err(format!(
            "pinned dependency '{path}' content identity mismatch"
        ));
    }
    let content = match kind {
        Kind::Font => {
            // This is exactly the engine's first-face loader, including TTC
            // semantics. No name resolve or substitute runs for pinned bytes.
            ab_glyph::FontVec::try_from_vec(bytes.clone())
                .map_err(|e| format!("pinned font '{path}' is invalid: {e}"))?;
            Content::Font(Arc::new(bytes))
        }
        Kind::Lut => Content::Lut(Arc::new(
            PinnedLut::from_bytes(&bytes).map_err(|e| format!("pinned LUT '{path}': {e}"))?,
        )),
    };
    Ok(Loaded { pin, content })
}
pub(crate) fn observe(path: &str, kind: Kind, expected: Option<&Pin>) -> Result<Pin, String> {
    Ok(read(path, kind, expected)?.pin)
}
/// Only actual timeline/materialized instance dependencies are prepared.
/// Unplaced bin sources can remain offline without disrupting other pictures.
type Required = (BTreeMap<String, Pin>, BTreeMap<String, String>);
fn required(p: &Project) -> Result<Required, String> {
    validate(p)?;
    let pins = &p.editorial.pinned_sequence_inputs;
    let mut out = BTreeMap::new();
    let mut aliases = BTreeMap::new();
    if !pins.is_empty() {
        for r in p.external_refs() {
            let kind = match r.kind {
                RefKind::Font => Kind::Font,
                RefKind::Lut => Kind::Lut,
                _ => continue,
            };
            // Transfer stores canonical absolute paths; a subsequently
            // authored relative spelling resolving to that same path is also
            // checked. We do not resolve family names against pinned files.
            if r.family {
                continue;
            }
            let resolved = p.resolve(&r.path);
            let direct = pins.get(&r.path);
            let native = pins.get(&resolved);
            if direct.zip(native).is_some_and(|(a, b)| a != b) {
                return Err(format!(
                    "conflicting pinned dependency aliases at '{}'",
                    r.field
                ));
            }
            if let Some(pin) = direct.or(native) {
                if pin.kind != kind {
                    return Err(format!("pinned dependency kind differs at '{}'", r.field));
                }
                if is_portable(&r.path, pin) && p.base_dir.is_none() {
                    return Err(
                        "portable pinned sequence dependency requires a project base directory"
                            .into(),
                    );
                }
                // The font/LUT renderer looks up by the resolved native path,
                // never the package-relative key or its old host path.
                aliases.insert(r.path, resolved.clone());
                out.insert(resolved, pin.clone());
            }
        }
    }
    Ok((out, aliases))
}
pub(crate) fn prepare(
    p: &Project,
    prior: &Arc<Prepared>,
    retain: bool,
) -> Result<Arc<Prepared>, String> {
    let mut files = BTreeMap::new();
    let (want, aliases) = required(p)?;
    for (path, pin) in want {
        let loaded = if retain {
            prior
                .files
                .get(&path)
                .filter(|x| x.pin == pin)
                .cloned()
                .map(Ok)
                .unwrap_or_else(|| read(&path, pin.kind, Some(&pin)))?
        } else {
            read(&path, pin.kind, Some(&pin))?
        };
        files.insert(path, loaded);
    }
    Ok(Arc::new(Prepared { files, aliases }))
}
thread_local! {
    static CURRENT:RefCell<Option<Arc<Prepared>>>=const{RefCell::new(None)};
}
pub(crate) struct Scope {
    prior: Option<Arc<Prepared>>,
    owns: bool,
}
impl Drop for Scope {
    fn drop(&mut self) {
        if self.owns {
            CURRENT.with(|p| *p.borrow_mut() = self.prior.take())
        }
    }
}
pub(crate) fn enter(p: &Project, prepared: &Arc<Prepared>) -> Result<Scope, String> {
    // Nested render calls share the parent's immutable original bytes.
    if CURRENT.with(|v| v.borrow().is_some()) || p.editorial.pinned_sequence_inputs.is_empty() {
        return Ok(Scope {
            prior: None,
            owns: false,
        });
    }
    let (want, aliases) = required(p)?;
    let ready = prepared.aliases == aliases
        && prepared.files.len() == want.len()
        && want
            .iter()
            .all(|(path, pin)| prepared.files.get(path).is_some_and(|x| x.pin == *pin));
    let snapshot = if ready {
        prepared.clone()
    } else {
        prepare(p, prepared, false)?
    };
    let prior = CURRENT.with(|v| v.borrow_mut().replace(snapshot));
    Ok(Scope { prior, owns: true })
}
fn current(path: &str) -> Option<Loaded> {
    CURRENT.with(|v| {
        let slot = v.borrow();
        let p = slot.as_ref()?;
        p.files
            .get(path)
            .or_else(|| p.aliases.get(path).and_then(|native| p.files.get(native)))
            .cloned()
    })
}
pub(crate) fn font(path: &str) -> Option<(String, Arc<Vec<u8>>)> {
    let x = current(path)?;
    match x.content {
        Content::Font(v) => Some((x.pin.sha256, v)),
        _ => None,
    }
}
pub(crate) fn lut(path: &str) -> Option<Arc<PinnedLut>> {
    match current(path)?.content {
        Content::Lut(v) => Some(v),
        _ => None,
    }
}
