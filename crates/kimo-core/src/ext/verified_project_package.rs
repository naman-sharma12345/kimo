//! Verified portable original-media collection. Unlike legacy collect this
//! exclusively copies full SHA-pinned original files, never name/size or
//! head-tail dedup. v1 deliberately supports the media-only external-input
//! profile; every unsupported non-media dependency is a blocking error.
use super::kit::*;
#[path = "verified_project_package/resources.rs"]
mod resources;
use crate::{
    deps::{self, DepRecord, Sha256},
    media_pins::{self, Pin},
    model::{Clip, Project, Source, Track},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{BufWriter, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
const FORMAT: &str = "kimo.verified_original_media_package.1";
const FORMAT_RESOURCES: &str = "kimo.verified_original_media_package.2";
const PROJECT: &str = "project.kimo";
const MANIFEST: &str = "verified_manifest.json";
const MAX_PROJECT: usize = 128 << 20;
const MAX_MANIFEST: usize = 8 << 20;
const MAX_MEDIA: usize = 4096;
const MAX_NODES: usize = 128_000;
static NEXT: AtomicU64 = AtomicU64::new(1);
fn total_media(m: &Manifest) -> Result<u64, String> {
    m.blobs.values().try_fold(0u64, |a, b| {
        a.checked_add(b.bytes)
            .ok_or("package media byte total overflow".into())
    })
}
fn hash_ok(h: &str) -> bool {
    h.len() == 64
        && h.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn media_name(pin: &Pin) -> Result<String, String> {
    if !hash_ok(&pin.sha256)
        || pin.bytes == 0
        || pin.extension.len() > 16
        || pin.extension.is_empty()
        || !pin
            .extension
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    {
        return Err("malformed media package pin identity".into());
    }
    Ok(format!("media/{}.{}", pin.sha256, pin.extension))
}
fn fail(what: &str) -> String {
    format!("verified original-media package does not support {what}; no partial package will be published")
}
fn effect(e: &crate::model::Effect, p: Option<&Project>) -> Result<(), String> {
    if e.kind == "lut" && e.strings.len() == 1 {
        if let (Some(path), Some(p)) = (e.strings.get("path"), p) {
            return resources::require(p, path, crate::sequence::pins::Kind::Lut, &e.id);
        }
    }
    // V1 supports numeric/keyframed built-in effects. String-bearing effect
    // configs may load a font, LUT, external auxiliary channel, graph, code
    // or path whose identity is outside this package profile. Refuse them
    // without trying to infer from a string's spelling.
    if !e.strings.is_empty() {
        return Err(fail(&format!(
            "string-bearing effect '{}' ({})",
            e.id, e.kind
        )));
    }
    Ok(())
}
fn mask_layer(l: &crate::masks::MaskLayer) -> Result<(), String> {
    if l.strings.keys().any(|k| k != "ref_clip") {
        return Err(fail(&format!("non-local mask dependency on '{}'", l.id)));
    }
    Ok(())
}
fn graph(g: &crate::color::node_graph::Graph, p: Option<&Project>) -> Result<(), String> {
    for n in g.nodes.values() {
        if let Some(e) = &n.effect {
            effect(e, p)?
        }
        if let Some(m) = &n.mask {
            mask_layer(m)?
        }
    }
    Ok(())
}
fn node_budget(b: &mut usize, n: usize) -> Result<(), String> {
    *b = b
        .checked_sub(n)
        .ok_or("verified package dependency traversal exceeds bounded node budget")?;
    Ok(())
}
fn clip(c: &Clip, p: &Project, b: &mut usize, depth: usize) -> Result<(), String> {
    crate::guard::check();
    node_budget(b, 1)?;
    if depth > 32 {
        return Err("verified package source graph exceeds bounded nesting depth".into());
    }
    match &c.source {
        Source::Media { asset } => {
            if !p.assets.contains_key(asset) || !p.editorial.pinned_media.contains_key(asset) {
                return Err(format!(
                    "clip '{}' has no verified original media asset '{asset}'",
                    c.id
                ));
            }
        }
        Source::Solid { .. }
        | Source::Gradient { .. }
        | Source::Shape { .. }
        | Source::Adjustment
        | Source::SpeedLines(_)
        | Source::GlitchConfetti(_)
        | Source::Particles { .. } => {}
        Source::Precomp { tracks, .. } => walk(tracks, p, b, depth + 1)?,
        Source::Text { font, .. } => {
            resources::require(p, font, crate::sequence::pins::Kind::Font, &c.id)?
        }
        _ => {
            return Err(fail(&format!(
                "source '{}' with potentially external scene/code/particle dependencies",
                c.id
            )))
        }
    }
    for e in &c.effects {
        effect(e, Some(p))?
    }
    if let Some(m) = &c.mask {
        for l in &m.layers {
            mask_layer(l)?
        }
    }
    if let Some(g) = &c.grade_graph {
        graph(g, Some(p))?
    }
    if c.transition_in
        .as_ref()
        .and_then(|t| t.spec.as_ref())
        .and_then(|s| s.graph.as_ref())
        .is_some()
    {
        return Err(fail(
            "programmable transition graph with unproven external closure",
        ));
    }
    Ok(())
}
fn walk(tracks: &[Track], p: &Project, b: &mut usize, depth: usize) -> Result<(), String> {
    if depth > 32 {
        return Err("verified package source graph exceeds bounded nesting depth".into());
    }
    node_budget(b, tracks.len())?;
    for c in tracks.iter().flat_map(|t| &t.clips) {
        clip(c, p, b, depth)?
    }
    Ok(())
}
/// Includes unplaced pool media, every canonical definition, named
/// historical version DAG, detached multicam angle, and materialized timeline.
fn profile(p: &Project) -> Result<(), String> {
    media_pins::validate(p)?;
    if p.assets.is_empty() || p.assets.len() > MAX_MEDIA {
        return Err(format!(
            "verified package needs 1..={MAX_MEDIA} explicitly pinned original media assets"
        ));
    }
    if p.assets.keys().ne(p.editorial.pinned_media.keys()) {
        let missing = p
            .assets
            .keys()
            .filter(|k| !p.editorial.pinned_media.contains_key(*k))
            .take(16)
            .cloned()
            .collect::<Vec<_>>();
        return Err(format!("pin every original media asset before packaging (including unplaced/historical media); unpinned IDs: {missing:?}"));
    }
    crate::sequence::pins::validate(p)?;
    if !p.hooks.is_empty() || !p.expr_scripts.is_empty() || !p.templates.is_empty() {
        return Err(fail(
            "dynamic file-import hooks, arbitrary expression scripts or template recipes",
        ));
    }
    if !p.occluders.is_empty()
        || !p.materials.is_empty()
        || !p.lights.is_empty()
        || p.comp3d.is_some()
        || p.ocio_view_delivery.is_some()
    {
        return Err(fail(
            "external occlusion, 3D materials/lights/compositor or OCIO delivery configuration",
        ));
    }
    for r in p.external_refs() {
        if r.owner.asset_id.is_some()
            && (r.field.starts_with("assets[") || r.field.starts_with("proxies["))
        {
            continue;
        }
        if r.owner.clip_id.is_some() && !r.family {
            let kind = match r.kind {
                deps::RefKind::Font => Some(crate::sequence::pins::Kind::Font),
                deps::RefKind::Lut => Some(crate::sequence::pins::Kind::Lut),
                _ => None,
            };
            if let Some(kind) = kind {
                resources::require(p, &r.path, kind, &r.field)?;
                continue;
            }
        }
        return Err(fail(&format!("external dependency {}", r.field)));
    }
    for g in p.grade_scopes.graphs.values() {
        graph(g, None)?
    }
    let mut budget = MAX_NODES;
    walk(&p.tracks, p, &mut budget, 0)?;
    for q in p.editorial.sequences.values() {
        walk(&q.tracks, p, &mut budget, 0)?
    }
    for version in p
        .editorial
        .sequence_versions
        .values()
        .flat_map(|labels| labels.values())
    {
        for q in version.sources.values() {
            walk(&q.tracks, p, &mut budget, 0)?
        }
    }
    for m in p.editorial.multicams.values() {
        for c in &m.angles {
            clip(c, p, &mut budget, 0)?
        }
    }
    crate::sequence::revisions::validate_persisted(p)?;
    crate::sequence::validate_snapshot(p)?;
    Ok(())
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Blob {
    sha256: String,
    bytes: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: String,
    reader_schema: u32,
    project: Blob,
    originals: BTreeMap<String, String>, // asset ID -> canonical package-relative blob
    original_names: BTreeMap<String, String>, // basename provenance only, never a path lookup
    blobs: BTreeMap<String, Blob>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    resources: resources::ManifestRows,
}
/// Hash while writing, rather than serializing a large project/revision
/// snapshot to an additional enormous intermediate Vec.
struct Output {
    inner: BufWriter<File>,
    sha: Sha256,
    bytes: u64,
    cap: u64,
}
impl Output {
    fn new(path: &Path, cap: u64) -> Result<Self, String> {
        let f = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(path)
            .map_err(|e| e.to_string())?;
        Ok(Self {
            inner: BufWriter::new(f),
            sha: Sha256::new(),
            bytes: 0,
            cap,
        })
    }
    fn finish(mut self) -> Result<Blob, String> {
        self.flush().map_err(|e| e.to_string())?;
        self.inner.get_ref().sync_all().map_err(|e| e.to_string())?;
        Ok(Blob {
            sha256: self.sha.finish_hex(),
            bytes: self.bytes,
        })
    }
}
impl Write for Output {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        crate::guard::check();
        let want = self
            .bytes
            .checked_add(b.len() as u64)
            .ok_or_else(|| std::io::Error::other("verified output overflow"))?;
        if want > self.cap {
            return Err(std::io::Error::other(
                "verified package file exceeds declared size bound",
            ));
        }
        let n = self.inner.write(b)?;
        self.sha.update(&b[..n]);
        self.bytes += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}
fn copy_original(source: &Path, dst: &Path, pin: &Pin) -> Result<Blob, String> {
    let before = crate::proxy::stamp(source)?;
    if before.bytes != pin.bytes {
        return Err("original size differs from pin; no package written".into());
    }
    let mut input = File::open(source).map_err(|e| e.to_string())?;
    let mut out = Output::new(dst, pin.bytes)?;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        crate::guard::check();
        let n = input.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
    }
    let written = out.finish()?;
    if written.bytes != pin.bytes
        || written.sha256 != pin.sha256
        || crate::proxy::stamp(source)? != before
    {
        return Err("original changed or failed exact SHA during media package copy".into());
    }
    // Independently re-read the staged, durable blob.
    let verified = crate::proxy::fingerprint(dst)?;
    media_pins::check_fingerprint(pin, &verified, "staged package original")?;
    Ok(written)
}
/// Private renderer snapshot of an existing pinned original. Shares the
/// exact streamed copy, independent byte verification and dependency record
/// used for portable packages; this does not publish a package or alter the
/// caller's project.
pub(crate) fn stage_pinned_original(source:&Path,dst:&Path,staged_asset:&crate::model::Asset,pin:&Pin)->Result<DepRecord,String>{
    copy_original(source,dst,pin)?;
    Ok(full_dep(staged_asset,pin))
}
fn full_dep(asset: &crate::model::Asset, pin: &Pin) -> DepRecord {
    DepRecord {
        kind: serde_json::to_value(deps::asset_kind(&asset.path))
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_else(|| "media".into()),
        rel_path: asset.path.clone(),
        abs_hint: String::new(),
        size: pin.bytes,
        sha256: pin.sha256.clone(),
        hash_mode: "full".into(),
        mtime: 0,
        status: "ok".into(),
    }
}
pub(super) fn destination(path: &str) -> Result<PathBuf, String> {
    if path.len() > 4096 || path.contains('\0') {
        return Err("invalid verified package destination path".into());
    }
    let p = Path::new(path);
    if !p.is_absolute() {
        return Err(
            "verified package destination must be an explicit absolute directory path".into(),
        );
    }
    let name = p
        .file_name()
        .filter(|s| !s.is_empty())
        .ok_or("verified package destination needs a new directory name")?;
    let parent = p
        .parent()
        .ok_or("verified package destination requires a parent")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if !parent.is_dir() {
        return Err("verified package destination parent must be an existing directory".into());
    }
    let dest = parent.join(name);
    refuse_existing(&dest)?;
    Ok(dest)
}
fn refuse_existing(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Err(format!(
            "verified package destination '{}' already exists; never overwrite",
            path.display()
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}
struct Stage {
    path: PathBuf,
    published: bool,
}
impl Stage {
    fn new(parent: &Path) -> Result<Self, String> {
        for _ in 0..64 {
            let path = parent.join(format!(
                ".kimo-verified-package-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => {
                    return Ok(Self {
                        path,
                        published: false,
                    })
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("cannot reserve unique verified package staging directory".into())
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        if !self.published {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}
#[cfg(unix)]
pub(crate) fn sync_dir(path: &Path) -> Result<(), String> {
    File::open(path)
        .map_err(|e| e.to_string())?
        .sync_all()
        .map_err(|e| e.to_string())
}
#[cfg(not(unix))]
pub(crate) fn sync_dir(_: &Path) -> Result<(), String> {
    Ok(())
}
#[cfg(target_os = "linux")]
pub(crate) fn publish(from: &Path, to: &Path) -> Result<(), String> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let a = CString::new(from.as_os_str().as_bytes()).map_err(|_| "invalid staging path")?;
    let b = CString::new(to.as_os_str().as_bytes()).map_err(|_| "invalid destination path")?;
    // RENAME_NOREPLACE prevents a competing destination creation from being
    // overwritten even if it is an empty directory.
    if unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            a.as_ptr(),
            libc::AT_FDCWD,
            b.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    } != 0
    {
        return Err(format!(
            "publish new verified directory without overwrite: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}
#[cfg(windows)]
pub(crate) fn publish(from: &Path, to: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }
    let a = from
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let b = to
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    // No MOVEFILE_REPLACE_EXISTING: Windows likewise refuses an existing
    // competing destination. WRITE_THROUGH requests durable completion.
    if unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), 0x8) } == 0 {
        return Err(format!(
            "publish new verified directory without overwrite: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}
#[cfg(not(any(target_os = "linux", windows)))]
pub(crate) fn publish(_: &Path, _: &Path) -> Result<(), String> {
    Err("atomic no-replace verified package directory publication currently supports Windows/Linux; no existing directory was changed".into())
}
fn collect(s: &mut Session, a: &Value) -> Result<Value, String> {
    profile(&s.project)?;
    let dest = destination(str_arg(a, "dest_dir")?)?;
    let parent = dest.parent().ok_or("package parent missing")?;
    let mut stage = Stage::new(parent)?;
    let media = stage.path.join("media");
    fs::create_dir(&media).map_err(|e| e.to_string())?;
    let mut copy = s.project.clone();
    let detached = copy.proxies.entries.len();
    copy.proxies.entries.clear();
    let mut originals = BTreeMap::new();
    let mut original_names = BTreeMap::new();
    let mut blobs = BTreeMap::<String, Blob>::new();
    let mut source_checks = Vec::new();
    let mut deps = BTreeMap::new();
    // Validate explicit resource redistribution and content before copying
    // potentially enormous original camera files.
    let resources = resources::collect(&s.project, &mut copy, &stage.path, a, &mut deps)?;
    for (id, old) in &s.project.assets {
        crate::guard::check();
        let pin = &s.project.editorial.pinned_media[id];
        let relative = media_name(pin)?;
        let native_dng=s.project.editorial.verified_dng.contains_key(id);
        let native_op1a=crate::ext::verified_op1a_source::registered_asset(&s.project,id);
        let native_aaf=crate::ext::aaf_tools::verified_external_edit::registered_asset(&s.project,id);
        let original=if native_dng||native_op1a||native_aaf {deps::resolve_path(s.project.base_dir.as_deref(),&old.path).path}else{media_pins::resolved_original(&s.project,old)?};
        // A duplicate blob is deduplicated only after *this* original
        // verifies its own expected full digest. Offline duplicates still
        // require an explicit verified relink before package collection.
        let native_fp=if native_op1a{crate::ext::verified_op1a_source::fingerprint_path(&s.project,old,&original)?}else if native_aaf{crate::ext::aaf_tools::verified_external_edit::fingerprint_path(&s.project,old,&original)?}else if native_dng{Some(crate::ext::verified_dng::package_fingerprint(&original,pin.bytes)?)}else{None};
        let stamp=match &native_fp{Some(fp)=>fp.stamp.clone(),None=>crate::proxy::stamp(&original)?};
        if let Some(blob) = blobs.get(&relative) {
            let fp = match native_fp {Some(fp)=>fp,None=>crate::proxy::fingerprint(&original)?};
            media_pins::check_fingerprint(pin, &fp, id)?;
            if fp.stamp != stamp || blob.sha256 != pin.sha256 || blob.bytes != pin.bytes {
                return Err("deduplicated original identity differs".into());
            }
        } else {
            let blob=if native_op1a{crate::ext::verified_op1a_source::package_copy(&s.project,old,&original,&stage.path.join(&relative))?;Blob{bytes:pin.bytes,sha256:pin.sha256.clone()}}else if native_aaf{crate::ext::aaf_tools::verified_external_edit::package_copy(&s.project,old,&original,&stage.path.join(&relative))?;Blob{bytes:pin.bytes,sha256:pin.sha256.clone()}}else if native_dng{
                let bytes=crate::ext::verified_dng::package_bytes(&original,pin.bytes,&pin.sha256)?;
                let mut out=Output::new(&stage.path.join(&relative),pin.bytes)?;
                out.write_all(&bytes).map_err(|e|e.to_string())?;
                out.finish()?
            }else{copy_original(&original,&stage.path.join(&relative),pin)?};
            blobs.insert(relative.clone(), blob);
        }
        source_checks.push((id.clone(),original, stamp));
        let asset = copy.assets.get_mut(id).ok_or("package asset missing")?;
        asset.path = relative.clone();
        deps.insert(relative.clone(), full_dep(asset, pin));
        originals.insert(id.clone(), relative);
        let basename = Path::new(&old.path)
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("invalid original media basename")?;
        original_names.insert(id.clone(), basename.to_owned());
    }
    // Original absolute hints are not needed inside the portable duplicate;
    // source project's original deps and all history remain untouched.
    copy.deps = Some(deps);
    copy.base_dir = Some(stage.path.clone());
    profile(&copy)?;
    let schema = crate::buildinfo::project_schema_version(&copy);
    crate::buildinfo::validate_project_schema(&copy, schema)?;
    crate::guard::check_project(&copy, crate::guard::limits())?;
    #[derive(Serialize)]
    struct Saved<'a> {
        kimo: Option<Value>,
        #[serde(flatten)]
        project: &'a Project,
    }
    let mut created = s.created_with.clone();
    let kimo = crate::buildinfo::saved_block_version(&mut created, schema);
    let mut out = Output::new(&stage.path.join(PROJECT), MAX_PROJECT as u64)?;
    serde_json::to_writer_pretty(
        &mut out,
        &Saved {
            kimo,
            project: &copy,
        },
    )
    .map_err(|e| e.to_string())?;
    let project = out.finish()?;
    let manifest = Manifest {
        format: if resources.is_empty() {
            FORMAT
        } else {
            FORMAT_RESOURCES
        }
        .into(),
        reader_schema: schema,
        project,
        originals,
        original_names,
        blobs,
        resources,
    };
    let media_bytes = total_media(&manifest)?;
    let mut out = Output::new(&stage.path.join(MANIFEST), MAX_MANIFEST as u64)?;
    serde_json::to_writer_pretty(&mut out, &manifest).map_err(|e| e.to_string())?;
    let m = out.finish()?;
    // Verify the complete staged project and package layout from disk
    // before making it visible, without relinking the live project.
    let verified = verify(&stage.path, Some(&m.sha256))?;
    for (id,path,stamp) in &source_checks {
        let now=if crate::ext::verified_op1a_source::registered_asset(&s.project,id){let a=&s.project.assets[id];let pin=&s.project.editorial.pinned_media[id];let fp=crate::ext::verified_op1a_source::fingerprint_path(&s.project,a,path)?.ok_or("OP1a package binding missing")?;media_pins::check_fingerprint(pin,&fp,id)?;fp.stamp}else if crate::ext::aaf_tools::verified_external_edit::registered_asset(&s.project,id){let a=&s.project.assets[id];let pin=&s.project.editorial.pinned_media[id];let fp=crate::ext::aaf_tools::verified_external_edit::fingerprint_path(&s.project,a,path)?.ok_or("reviewed AAF package binding missing")?;media_pins::check_fingerprint(pin,&fp,id)?;fp.stamp}else if s.project.editorial.verified_dng.contains_key(id){
            let pin=&s.project.editorial.pinned_media[id];let fp=crate::ext::verified_dng::package_fingerprint(path,pin.bytes)?;
            media_pins::check_fingerprint(pin,&fp,id)?;fp.stamp
        }else{crate::proxy::stamp(path)?};
        if now != *stamp {
            return Err("original path changed while verified package was being written; no package published".into());
        }
    }
    sync_dir(&media)?;
    sync_dir(&stage.path)?;
    refuse_existing(&dest)?;
    publish(&stage.path, &dest)?;
    stage.published = true;
    // Unix supplies an actual directory fsync; on Windows the
    // MoveFileExW WRITE_THROUGH request is not a parent-directory fsync.
    let parent_synced = cfg!(unix) && sync_dir(parent).is_ok();
    Ok(
        json!({"directory":dest,"project":dest.join(PROJECT),"manifest":dest.join(MANIFEST),
        "manifest_sha256":m.sha256,"verified_assets":manifest.originals.len(),"distinct_media_files":manifest.blobs.len(),"media_bytes":media_bytes,"verified_pinned_resources":manifest.resources.len(),
        "canonical_sources":verified.project.editorial.sequences.len(),"historical_versions":verified.project.editorial.sequence_versions.values().map(|v|v.len()).sum::<usize>(),
        "detached_proxy_records":detached,"parent_directory_sync":parent_synced,
        "project_changed":false,"note":"Portable pinned original-media package; verified original files copied, never hard-linked, transcoded or overwritten. Source project, files and canonical history were not modified."}),
    )
}
fn strict_file(path: &Path) -> Result<(), String> {
    let m = fs::symlink_metadata(path)
        .map_err(|e| format!("package file '{}': {e}", path.display()))?;
    if !m.is_file() || m.file_type().is_symlink() {
        return Err(format!(
            "package file '{}' is not a real regular file",
            path.display()
        ));
    }
    Ok(())
}
fn canonical_blob(root: &Path, relative: &str) -> Result<PathBuf, String> {
    canonical_member(root, "media", relative)
}
fn canonical_member(root: &Path, folder: &str, relative: &str) -> Result<PathBuf, String> {
    let media = root.join(folder);
    let st = fs::symlink_metadata(&media).map_err(|e| e.to_string())?;
    if !st.is_dir() || st.file_type().is_symlink() {
        return Err("verified package content directory must not be a symlink".into());
    }
    let canonical_media = media.canonicalize().map_err(|e| e.to_string())?;
    if canonical_media.parent() != Some(root)
        || canonical_media.file_name().and_then(|n| n.to_str()) != Some(folder)
    {
        return Err("verified package media directory escapes its canonical root".into());
    }
    let path = root.join(relative);
    strict_file(&path)?;
    let canonical = path.canonicalize().map_err(|e| e.to_string())?;
    if canonical.parent() != Some(canonical_media.as_path())
        || canonical.file_name() != path.file_name()
    {
        return Err("verified package blob escapes its canonical media directory".into());
    }
    Ok(canonical)
}
fn read_bounded(path: &Path, cap: usize) -> Result<(Vec<u8>, Blob), String> {
    strict_file(path)?;
    let before = crate::proxy::stamp(path)?;
    if before.bytes == 0 || before.bytes > cap as u64 {
        return Err(format!(
            "package file '{}' length exceeds its bound",
            path.display()
        ));
    }
    let need = usize::try_from(before.bytes).map_err(|_| "package file length overflow")?;
    crate::resource_limits::reserve(
        need.checked_mul(4)
            .ok_or("package parse memory bound overflow")?,
    )?;
    let mut bytes = Vec::with_capacity(need);
    File::open(path)
        .map_err(|e| e.to_string())?
        .take(cap as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() != need || crate::proxy::stamp(path)? != before {
        return Err("package metadata file changed or truncated while reading".into());
    }
    let h = deps::sha256_hex(&bytes);
    Ok((
        bytes,
        Blob {
            sha256: h,
            bytes: before.bytes,
        },
    ))
}
struct Checked {
    root: PathBuf,
    project: Project,
    creator: Option<Value>,
    manifest: Manifest,
    digest: String,
}
fn verify(directory: &Path, expected: Option<&str>) -> Result<Checked, String> {
    let root = directory
        .canonicalize()
        .map_err(|e| format!("package directory unavailable: {e}"))?;
    if !root.is_dir() {
        return Err("verified package root must be a directory".into());
    }
    let mdir = root.join("media");
    let stat = fs::symlink_metadata(&mdir).map_err(|e| e.to_string())?;
    if !stat.is_dir() || stat.file_type().is_symlink() {
        return Err("verified package media directory must not be a symlink".into());
    }
    let (mbytes, digest) = read_bounded(&root.join(MANIFEST), MAX_MANIFEST)?;
    if expected.is_some_and(|want| want != digest.sha256) {
        return Err(
            "verified package manifest SHA-256 changed or differs from the reviewed digest".into(),
        );
    }
    let manifest: Manifest = serde_json::from_slice(&mbytes)
        .map_err(|e| format!("invalid verified original-media manifest: {e}"))?;
    if serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())? != mbytes {
        return Err("noncanonical verified manifest (duplicate keys or modified encoding)".into());
    }
    let expected_format = if manifest.resources.is_empty() {
        FORMAT
    } else {
        FORMAT_RESOURCES
    };
    if manifest.format != expected_format
        || manifest.reader_schema > crate::buildinfo::SCHEMA_VERSION
        || manifest.originals.is_empty()
        || manifest.originals.len() > MAX_MEDIA
        || manifest.blobs.len() > MAX_MEDIA
    {
        return Err("unsupported or out-of-bounds verified original-media manifest".into());
    }
    let (bytes, project_hash) = read_bounded(&root.join(PROJECT), MAX_PROJECT)?;
    if manifest.project.bytes != project_hash.bytes
        || manifest.project.sha256 != project_hash.sha256
        || !hash_ok(&manifest.project.sha256)
    {
        return Err(
            "package project SHA-256 or byte length does not match verified manifest".into(),
        );
    }
    let mut raw: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    let header = raw
        .get("kimo")
        .cloned()
        .ok_or("verified packaged project lacks reader schema header")?;
    if header["schema_version"].as_u64() != Some(manifest.reader_schema as u64) {
        return Err("verified packaged project reader schema mismatch".into());
    }
    let creator = header.get("created_with").cloned();
    crate::migrations::migrate(&mut raw, manifest.reader_schema);
    let mut p: Project = serde_json::from_value(raw).map_err(|e| e.to_string())?;
    p.base_dir = Some(root.clone());
    profile(&p)?;
    crate::buildinfo::validate_project_schema(&p, manifest.reader_schema)?;
    crate::guard::check_project(&p, crate::guard::limits())?;
    if !p.proxies.entries.is_empty() {
        return Err(
            "verified original-media package must not retain external proxy records".into(),
        );
    }
    if p.assets.keys().ne(manifest.originals.keys())
        || p.assets.keys().ne(manifest.original_names.keys())
    {
        return Err("package asset map does not exactly cover original media pool".into());
    }
    if manifest.original_names.values().any(|x| {
        x.is_empty() || x.len() > 4096 || x.chars().any(|c| matches!(c, '/' | '\\' | '\0'))
    }) {
        return Err("package original-name provenance must contain basenames, not paths".into());
    }
    let mut required = BTreeMap::<String, (String, u64)>::new();
    for (id, a) in &p.assets {
        let pin = &p.editorial.pinned_media[id];
        let relative = media_name(pin)?;
        if manifest.originals.get(id) != Some(&relative) || a.path != relative {
            return Err(format!(
                "packaged asset '{id}' has noncanonical, escaping or unmapped path"
            ));
        }
        let d = p
            .deps
            .as_ref()
            .and_then(|d| d.get(&relative))
            .ok_or("required package full dependency record missing")?;
        if !d.abs_hint.is_empty() || d.rel_path != relative {
            return Err(
                "package dependency records must use portable relative blob paths, not host hints"
                    .into(),
            );
        }
        if let Some(prior) = required.insert(relative.clone(), (pin.sha256.clone(), pin.bytes)) {
            if prior != (pin.sha256.clone(), pin.bytes) {
                return Err("conflicting verified package duplicate media identity".into());
            }
        }
    }
    if required.keys().ne(manifest.blobs.keys()) {
        return Err(
            "verified package contains missing or unreferenced blob/dependency rows".into(),
        );
    }
    for (relative, (sha, bytes)) in &required {
        crate::guard::check();
        let blob = &manifest.blobs[relative];
        if blob.sha256 != *sha || blob.bytes != *bytes || !hash_ok(&blob.sha256) || blob.bytes == 0
        {
            return Err("verified media blob manifest conflicts with original pin".into());
        }
        // relative is derived from validated full SHA and media suffix, not a
        // caller path. No manifest file may escape the fixed media directory.
        let blob_path = canonical_blob(&root, relative)?;
        let op_asset=p.assets.values().find(|a|a.path==*relative&&crate::ext::verified_op1a_source::registered_asset(&p,&a.id));
        let aaf_asset=p.assets.values().find(|a|a.path==*relative&&crate::ext::aaf_tools::verified_external_edit::registered_asset(&p,&a.id));
        let actual=if let Some(a)=op_asset{crate::ext::verified_op1a_source::fingerprint_path(&p,a,&blob_path)?.ok_or("OP1a package native member missing")?}else if let Some(a)=aaf_asset{crate::ext::aaf_tools::verified_external_edit::inspect_reviewed_member(&p,a,&blob_path)?;crate::ext::aaf_tools::verified_external_edit::fingerprint_path(&p,a,&blob_path)?.ok_or("reviewed AAF package member missing")?}else if relative.to_ascii_lowercase().ends_with(".dng"){crate::ext::verified_dng::package_fingerprint(&blob_path,*bytes)?}else{crate::proxy::fingerprint(&blob_path)?};
        if actual.sha256 != *sha || actual.stamp.bytes != *bytes {
            return Err(format!(
                "verified original-media blob '{relative}' content identity mismatch"
            ));
        }
    }
    resources::verify(&root, &p, &manifest.resources, &mut required)?;
    if p.deps.as_ref().is_none_or(|d| d.keys().ne(required.keys())) {
        return Err(
            "verified package contains missing or unreferenced blob/dependency rows".into(),
        );
    }
    Ok(Checked {
        root,
        project: p,
        creator,
        manifest,
        digest: digest.sha256,
    })
}
fn report(c: &Checked) -> Result<Value, String> {
    Ok(
        json!({"directory":c.root,"manifest_sha256":c.digest,"verified_assets":c.manifest.originals.len(),"distinct_media_files":c.manifest.blobs.len(),"media_bytes":total_media(&c.manifest)?,"verified_pinned_resources":c.manifest.resources.len(),
        "canonical_sources":c.project.editorial.sequences.len(),"historical_versions":c.project.editorial.sequence_versions.values().map(|v|v.len()).sum::<usize>(),
        "project_changed":false,"reader_schema":c.manifest.reader_schema}),
    )
}
fn inspect(_s: &mut Session, a: &Value) -> Result<Value, String> {
    let expected = match a.get("manifest_sha256") {
        None => None,
        Some(v) => Some(
            v.as_str()
                .filter(|s| hash_ok(s))
                .ok_or("manifest_sha256 must be a reviewed SHA-256 string")?,
        ),
    };
    let c = verify(Path::new(str_arg(a, "directory")?), expected)?;
    report(&c)
}
fn open(s: &mut Session, a: &Value) -> Result<Value, String> {
    let digest = str_arg(a, "manifest_sha256")?;
    if !hash_ok(digest) {
        return Err(
            "manifest_sha256 must be the reviewed SHA-256 from verified package collect/inspect"
                .into(),
        );
    }
    // Exactly like load_project, this independently verified replacement is
    // not an edit of a locked track in the previous project. The complete
    // previous snapshot, including all track locks, is kept by undo.
    let c = verify(Path::new(str_arg(a, "directory")?), Some(digest))?;
    let mut r = report(&c)?;
    let mut candidate = c.project;
    // The on-disk .kimo remains portable. A live opened project uses the
    // actual verified local package blob paths, so a later Save As elsewhere
    // still resolves those originals. Never rewrite the package files.
    let mut deps = BTreeMap::new();
    let mut verified = BTreeSet::new();
    for (id, asset) in &mut candidate.assets {
        let path = canonical_blob(&c.root, &asset.path)?;
        if verified.insert(path.clone()) {
            let fp = crate::proxy::fingerprint(&path)?;
            media_pins::check_fingerprint(&candidate.editorial.pinned_media[id], &fp, id)?;
        }
        let text = path.to_str().ok_or("non-UTF8 package original path")?;
        asset.path = text.into();
        deps.insert(
            asset.path.clone(),
            full_dep(asset, &candidate.editorial.pinned_media[id]),
        );
    }
    resources::open(&c.root, &mut candidate, &c.manifest.resources, &mut deps)?;
    candidate.deps = Some(deps);
    profile(&candidate)?;
    crate::buildinfo::validate_project_schema(&candidate, c.manifest.reader_schema)?;
    crate::guard::check_project(&candidate, crate::guard::limits())?;
    let mut others = vec![&s.project];
    others.extend(s.undo.iter());
    others.extend(s.redo.iter());
    others.extend(s.checkpoints.iter().map(|(_, p, _)| p));
    candidate.continue_ids_after_load(&others);
    s.project = candidate;
    s.created_with = c.creator;
    s.cache = crate::render::Cache::new();
    s.fcache.clear();
    s.audio_decode_cache.clear();
    s.source_marks.clear();
    deps::set_base_dir(s.project.base_dir.clone());
    r["project_changed"] = json!(true);
    r["note"]=json!("Verified portable package opened as one live project replacement. Absolute local original paths are in the session only; package files are unchanged. Named canonical revisions are retained; transient source-session history was not packaged.");
    Ok(r)
}
pub fn commands() -> Vec<Command> {
    vec![
        Command{name:"pin_project_font_lut_inputs",description:"Verify and pin explicit local font and .cube inputs across live, reusable and saved historical clip scopes. Canonicalize paths without changing authored values or prior full identity. No family fallback, redistribution permission or unsupported dependency handling. Optional dry-run is read-only.",mutates:true,schema:obj(vec![("dry_run",json!({"type":"boolean","description":"verify exact bytes and show planned bindings without changing project or history"}))],&[]),run:resources::pin_project},
        Command{name:"collect_verified_original_media",description:"Create a portable self-contained package of explicitly pinned original media and project revisions. Full SHA copy and verification, no heuristic dedup, no source modification. Optional exact pinned font/LUT resources, caller-authorized font licenses; destination must not exist.",mutates:false,schema:obj(vec![("dest_dir",s("new absolute local package directory; existing parent")),("font_licenses",json!({"type":"array","items":{"type":"object","properties":{"font_sha256":{"type":"string"},"redistribution_authorized":{"type":"boolean"},"license_path":{"type":"string","description":"absolute supplied complete font license/copyright notice text"}},"required":["font_sha256","redistribution_authorized","license_path"],"additionalProperties":false},"description":"explicit redistribution authorization and supplied notice for each exact pinned font SHA-256; omit when no fonts"}))],&["dest_dir"]),run:collect},
        Command{name:"inspect_verified_project_package",description:"Verify the complete original-media package manifest, project snapshot and all exact source blobs. Reject escaping paths, symlinks, missing or changed originals; read-only.",mutates:false,schema:obj(vec![("directory",s("verified package directory")),("manifest_sha256",s("optional expected reviewed manifest digest"))],&["directory"]),run:inspect},
        Command{name:"open_verified_project_package",description:"Open a reviewed exact original-media package after full manifest and source verification. Stable asset/source IDs and named revisions; one undoable live project replacement; never overwrite package files.",mutates:true,schema:obj(vec![("directory",s("verified package directory")),("manifest_sha256",s("SHA-256 from collect or inspect"))],&["directory","manifest_sha256"]),run:open}
    ]
}
