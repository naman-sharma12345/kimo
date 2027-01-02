//! Immutable file inputs for imported reusable title/color templates.
//! No path-only font fallback or stat-only LUT cache may override these bytes.
use crate::{color::lut::PinnedLut, deps::RefKind, model::Project};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    io::Read,
    marker::PhantomData,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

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
fn load_required(
    want: BTreeMap<String, Pin>,
    aliases: BTreeMap<String, String>,
    prior: &Arc<Prepared>,
    retain: bool,
) -> Result<Arc<Prepared>, String> {
    let mut files = BTreeMap::new();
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
pub(crate) fn prepare(
    p: &Project,
    prior: &Arc<Prepared>,
    retain: bool,
) -> Result<Arc<Prepared>, String> {
    let (want, aliases) = required(p)?;
    // A temporal nested checkout can prepare a separate Cache while its
    // caller's immutable frame is still active. Reuse only the same project
    // registry/base's proven bytes; never re-open changed originals midway.
    let inherited = CURRENT.with(|slot| {
        slot.borrow()
            .as_ref()
            .filter(|a| a.matches_project(p))
            .map(|a| a.prepared.clone())
    });
    if let Some(snapshot) = inherited {
        load_required(want, aliases, &snapshot, true)
    } else {
        load_required(want, aliases, prior, retain)
    }
}
#[derive(Clone)]
struct Active {
    prepared: Arc<Prepared>,
    registry: Arc<Registry>,
    base_dir: Option<PathBuf>,
}
impl Active {
    fn matches_project(&self, p: &Project) -> bool {
        self.base_dir == p.base_dir && self.registry.as_ref() == &p.editorial.pinned_sequence_inputs
    }
}
// thread-local-ok: per-frame immutable verified resource checkout; each frame worker enters from the Arc cache, nested compatible scopes share only proven aliases/bytes, unrelated scopes replace/suspend and !Send RAII restores on the owning thread (including panic). Pixel workers receive already resolved LUT/font data, not this TLS slot.
thread_local! {
    static CURRENT:RefCell<Option<Active>>=const{RefCell::new(None)};
}
pub(crate) struct Scope {
    prior: Option<Active>,
    owns: bool,
    // The guard restores TLS on the SAME thread that installed it.
    _local: PhantomData<Rc<()>>,
}
impl Scope {
    fn unchanged() -> Self {
        Self {
            prior: None,
            owns: false,
            _local: PhantomData,
        }
    }
    fn replace(value: Option<Active>) -> Self {
        let prior = CURRENT.with(|slot| std::mem::replace(&mut *slot.borrow_mut(), value));
        Self {
            prior,
            owns: true,
            _local: PhantomData,
        }
    }
}
impl Drop for Scope {
    fn drop(&mut self) {
        if self.owns {
            CURRENT.with(|p| *p.borrow_mut() = self.prior.take());
        }
    }
}
fn covers(
    snapshot: &Prepared,
    want: &BTreeMap<String, Pin>,
    aliases: &BTreeMap<String, String>,
) -> bool {
    want.iter()
        .all(|(path, pin)| snapshot.files.get(path).is_some_and(|x| x.pin == *pin))
        && aliases
            .iter()
            .all(|(name, path)| snapshot.aliases.get(name) == Some(path))
}
pub(crate) fn enter(p: &Project, prepared: &Arc<Prepared>) -> Result<Scope, String> {
    let active = CURRENT.with(|slot| slot.borrow().clone());
    if p.editorial.pinned_sequence_inputs.is_empty() {
        // Even ordinary unpinned root frames own their path base. A second
        // Session loading a project may change deps::BASE_DIR while this
        // project's parallel export workers are still drawing. Never use
        // that process-global directory for this frame's font or LUT.
        if active.as_ref().is_some_and(|a| a.matches_project(p)) {
            return Ok(Scope::unchanged());
        }
        // A genuinely unpinned scope must not inherit another project's
        // earlier prepared aliases/bytes, including a stale render Cache.
        // Share empty Arc allocations across these lightweight frame scopes.
        static EMPTY: std::sync::OnceLock<(Arc<Prepared>, Arc<Registry>)> =
            std::sync::OnceLock::new();
        let (prepared, registry) =
            EMPTY.get_or_init(|| (Arc::new(Prepared::default()), Arc::new(Registry::new())));
        return Ok(Scope::replace(Some(Active {
            prepared: prepared.clone(),
            registry: registry.clone(),
            base_dir: p.base_dir.clone(),
        })));
    }
    let (want, aliases) = required(p)?;
    let compatible = active.as_ref().filter(|x| x.matches_project(p));
    if let Some(prior) = compatible {
        if covers(&prior.prepared, &want, &aliases) {
            return Ok(Scope::unchanged());
        }
    }
    // Root/independent worker must not expose extra aliases from a different
    // prepared project. A same-project nested expansion may reuse already
    // admitted immutable bytes, but any newly requested pin is verified.
    let snapshot = if let Some(prior) = compatible {
        load_required(want, aliases, &prior.prepared, true)?
    } else if prepared.files.len() == want.len()
        && prepared.aliases == aliases
        && covers(prepared, &want, &aliases)
    {
        prepared.clone()
    } else {
        load_required(want, aliases, prepared, false)?
    };
    Ok(Scope::replace(Some(Active {
        prepared: snapshot,
        registry: Arc::new(p.editorial.pinned_sequence_inputs.clone()),
        base_dir: p.base_dir.clone(),
    })))
}
fn current(path: &str) -> Option<Loaded> {
    CURRENT.with(|v| {
        let slot = v.borrow();
        let active = slot.as_ref()?;
        let p = &active.prepared;
        p.files
            .get(path)
            .or_else(|| p.aliases.get(path).and_then(|native| p.files.get(native)))
            .or_else(|| {
                let native = crate::deps::resolve_path(active.base_dir.as_deref(), path).path;
                p.files.get(native.to_string_lossy().as_ref())
            })
            .cloned()
    })
}
/// Deep font/LUT path readers must use the owning project's directory
/// while a frame's project resource scope is active (including an unpinned
/// root). A process-global base from a concurrently loaded project is never
/// the frame owner's relative resource directory or an alias for its pins.
/// Outside a frame scope, direct legacy tool resolution is unchanged.
pub(crate) fn resolve_scoped(path: &str) -> String {
    crate::deps::resolve_str(path)
}
/// None means no frame is active (legacy direct callers use the ambient
/// session base). Some(None) means an unsaved frame owner explicitly
/// resolves from the process CWD, not another session's ambient base.
/// Deliberately only inspect TLS; calling the path resolver here would recurse.
pub(crate) fn frame_base() -> Option<Option<PathBuf>> {
    CURRENT.with(|slot| slot.borrow().as_ref().map(|ctx| ctx.base_dir.clone()))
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

#[cfg(test)]
mod scope_tests {
    use super::*;
    use crate::{
        commands::{dispatch, Session},
        render,
    };
    use serde_json::{json, Value};
    use std::fs;
    const LUT:&[u8]=b"LUT_3D_SIZE 2\n0.1 0.0 0.2\n0.8 0.0 0.2\n0.1 0.7 0.2\n0.8 0.7 0.2\n0.1 0.0 0.9\n0.8 0.0 0.9\n0.1 0.7 0.9\n0.8 0.7 0.9\n";
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let d = std::env::temp_dir().join(format!(
                "kimo-pin-scope-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir(&d).unwrap();
            Self(d)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn op(s: &mut Session, n: &str, a: Value) -> Value {
        dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
    }
    fn identity(bytes: &[u8], kind: Kind) -> Pin {
        Pin {
            kind,
            sha256: crate::deps::sha256_hex(bytes),
            bytes: bytes.len() as u64,
        }
    }
    fn add_pin(p: &mut Project, name: &str, pin: Pin) {
        p.deps.get_or_insert_with(Default::default).insert(
            name.into(),
            crate::deps::DepRecord {
                kind: match pin.kind {
                    Kind::Font => "font",
                    Kind::Lut => "lut",
                }
                .into(),
                rel_path: name.into(),
                size: pin.bytes,
                sha256: pin.sha256.clone(),
                hash_mode: "full".into(),
                status: "ok".into(),
                ..Default::default()
            },
        );
        p.editorial.pinned_sequence_inputs.insert(name.into(), pin);
    }
    fn plate(s: &mut Session, path: &str) -> String {
        op(
            s,
            "project_set",
            json!({"width":128,"height":80,"fps":24,"render_quality":"current"}),
        );
        let tr = op(s, "add_track", json!({}))["track_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let c=op(s,"add_clip",json!({"track_id":tr,"source_type":"solid","start":0,"duration":1,"color":[0.2,0.4,0.7]}))["clip_id"].as_str().unwrap().to_owned();
        op(
            s,
            "add_effect",
            json!({"clip_id":c,"kind":"lut","params":{"intensity":1},"strings":{"path":path}}),
        );
        c
    }
    fn altered() -> Vec<u8> {
        let mut b = LUT.to_vec();
        let i = b.windows(3).position(|v| v == b"0.1").unwrap();
        b[i + 2] = b'6';
        b
    }
    #[test]
    fn scope_recognizes_identity_suspends_unpinned_and_restores_after_unwind() {
        let d = Temp::new();
        let path = d.0.join("look.cube");
        let n = path.to_str().unwrap();
        fs::write(&path, LUT).unwrap();
        let mut s = Session::new();
        plate(&mut s, n);
        let a = identity(LUT, Kind::Lut);
        add_pin(&mut s.project, n, a.clone());
        let ready = prepare(&s.project, &Arc::new(Prepared::default()), false).unwrap();
        let old = enter(&s.project, &ready).unwrap();
        assert_eq!(current(n).unwrap().pin, a);
        let bbytes = altered();
        fs::write(&path, &bbytes).unwrap();
        let b = identity(&bbytes, Kind::Lut);
        let mut other = s.project.clone();
        add_pin(&mut other, n, b.clone());
        let bready = prepare(&other, &Arc::new(Prepared::default()), false).unwrap();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _nested = enter(&other, &bready).unwrap();
            assert_eq!(current(n).unwrap().pin, b);
            let mut unpinned = other.clone();
            unpinned.editorial.pinned_sequence_inputs.clear();
            {
                let _suspend = enter(&unpinned, &bready).unwrap();
                assert!(current(n).is_none());
            }
            assert_eq!(current(n).unwrap().pin, b);
            panic!("synthetic nested unwind");
        }));
        assert!(result.is_err());
        assert_eq!(current(n).unwrap().pin, a);
        // A fresh temporal cache of the same admitted project reads the
        // already verified old bytes, even though the file on disk changed.
        let temporal = prepare(&s.project, &Arc::new(Prepared::default()), false).unwrap();
        assert_eq!(temporal.files[n].pin, a);
        drop(old);
        assert!(current(n).is_none());
        assert!(prepare(&s.project, &Arc::new(Prepared::default()), false).is_err());
    }
    #[test]
    fn portable_nested_pins_are_exact_in_independent_frame_workers_and_alone_render() {
        let d = Temp::new();
        fs::create_dir(d.0.join("resources")).unwrap();
        let lp = identity(LUT, Kind::Lut);
        let name = portable_name(&lp, "cube").unwrap();
        let lut_path = d.0.join(&name);
        fs::write(&lut_path, LUT).unwrap();
        let font_bytes =
            fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fonts/Montserrat-Var.ttf"))
                .unwrap();
        let fp = identity(&font_bytes, Kind::Font);
        let font_name = portable_name(&fp, "ttf").unwrap();
        let font_path = d.0.join(&font_name);
        fs::write(&font_path, &font_bytes).unwrap();
        let mut s = Session::new();
        s.project.base_dir = Some(d.0.clone());
        let bg = plate(&mut s, &name);
        let tr = op(&mut s, "add_track", json!({}))["track_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let title=op(&mut s,"add_text",json!({"track_id":tr,"text":"TITLE","font":font_name,"start":0,"duration":1,"size":28,"color":[1,1,1]}))["clip_id"].as_str().unwrap().to_owned();
        let group = op(&mut s, "group_clips", json!({"clip_ids":[bg,title]}))["clip_id"]
            .as_str()
            .unwrap()
            .to_owned();
        add_pin(&mut s.project, &name, lp);
        add_pin(&mut s.project, &font_name, fp);
        let mut cache = render::Cache::new();
        render::prepare_at(&s.project, &mut cache, Some(0.25)).unwrap();
        let baseline = render::render_frame(&s.project, 0.25, &cache).unwrap().d;
        assert!(baseline
            .chunks_exact(4)
            .any(|p| p[0] > 0.95 && p[1] > 0.95 && p[2] > 0.95));
        let alone = render::render_clip_alone(&s.project, &group, 0.25, &cache)
            .expect("portable pinned nested standalone donor with full dependency identities")
            .d;
        assert_eq!(baseline.len(), alone.len());
        // Same-length actual valid LUT decoy and invalid font bytes: frame
        // workers must never fall back to a path-only decoder mid-checkout.
        fs::write(&lut_path, altered()).unwrap();
        fs::write(&font_path, vec![0; font_bytes.len()]).unwrap();
        std::thread::scope(|sc| {
            for _ in 0..3 {
                let p = &s.project;
                let c = &cache;
                let want = &baseline;
                let want_alone = &alone;
                let id = &group;
                crate::guard::scope_spawn(sc, move || {
                    assert!(CURRENT.with(|v| v.borrow().is_none()));
                    let got = render::render_frame(p, 0.25, c).unwrap();
                    assert_eq!(&got.d, want, "worker must use immutable checked pin bytes");
                    let isolated =
                        render::render_clip_alone(p, id, 0.25, c).expect("isolated nested worker");
                    assert_eq!(&isolated.d, want_alone);
                    assert!(CURRENT.with(|v| v.borrow().is_none()));
                });
            }
        });
        assert!(CURRENT.with(|v| v.borrow().is_none()));
        assert!(
            render::prepare_at(&s.project, &mut render::Cache::new(), Some(0.25))
                .unwrap_err()
                .contains("content identity mismatch")
        );
    }
}
