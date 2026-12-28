//! Canonical chunk reuse is a content-bound delivery profile, not a stat
//! cache hit. This first profile seals plain, top-level local MOV/MP4 assets
//! for actual render/mix consumption and independently seals actual indexed
//! chunks before joining. Other projects remain canonical fresh renders.
use super::certified_seek::{self, Snapshot};
use crate::{
    model::{Project, Source},
    proxy::Fingerprint,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const MAX_ITEM: u64 = 256 << 20;
const MAX_SOURCE_SUM: u64 = 2 << 30;
const MAX_SOURCES: usize = 8;
const MAX_JOIN_SUM: u64 = 4 << 30;
const MAX_JOIN_PARTS: usize = 4096;
// Unbound fresh jobs have no trusted reusable input receipts; they may
// finish very large generated chunks with uncached pre/post join reads.
const MAX_FRESH_PART: u64 = 16 << 30;
pub(crate) const PRODUCER: &str = "canonical_bound_v1";
fn deadline() -> Result<Instant, String> {
    Instant::now()
        .checked_add(Duration::from_secs(
            120.min(crate::guard::limits().export_timeout_s),
        ))
        .ok_or("canonical delivery hash deadline overflow".into())
}
fn absolute(p: &Path) -> Result<PathBuf, String> {
    let p = if p.is_absolute() {
        p.to_owned()
    } else {
        std::env::current_dir().map_err(|e| e.to_string())?.join(p)
    };
    if !p.is_absolute() {
        return Err("ambiguous native source path".into());
    }
    Ok(p)
}
fn same(a: &Fingerprint, b: &Fingerprint) -> bool {
    a.stamp == b.stamp && a.sha256 == b.sha256
}
pub(crate) fn fresh_chunk(path: &Path) -> Result<Fingerprint, String> {
    certified_seek::fresh_chunk_fingerprint(path, MAX_FRESH_PART, deadline()?)
}
/// Verify the real native packet count independently of the index and
/// before joining. Each bound reader consumes its immutable checkout;
/// stderr diagnostics, partial stdout and failed native exit never count.
pub(crate) fn fresh_packet_count(path: &Path) -> Result<u64, String> {
    let mut cmd = std::process::Command::new("ffprobe");
    cmd.args([
        "-v",
        "error",
        "-threads",
        "1",
        "-protocol_whitelist",
        "file,pipe",
        "-format_whitelist",
        "mov",
        "-count_packets",
        "-select_streams",
        "v:0",
        "-show_entries",
        "stream=nb_read_packets",
        "-of",
        "json",
    ])
    .arg(path);
    let out = crate::color::process::capture_strict(
        &mut cmd,
        4096,
        Duration::from_secs(60.min(crate::guard::limits().export_timeout_s)),
    )?;
    let v: Value =
        serde_json::from_slice(&out).map_err(|_| "invalid canonical chunk count evidence")?;
    let stream = v["streams"]
        .as_array()
        .filter(|x| x.len() == 1)
        .and_then(|x| x.first())
        .ok_or("missing canonical picture count stream")?;
    stream["nb_read_packets"]
        .as_u64()
        .or_else(|| stream["nb_read_packets"].as_str()?.parse().ok())
        .filter(|n| *n > 0)
        .ok_or("invalid canonical chunk packet count".into())
}

struct SourceReceipt {
    original: PathBuf,
    snapshot: Snapshot,
}
pub(crate) struct JobSources {
    pub(crate) project: Project,
    receipts: Vec<SourceReceipt>,
    pub(crate) files: BTreeMap<String, (String, u64)>,
}
impl JobSources {
    pub(crate) fn prepare(p: &Project) -> Result<Self, String> {
        // Keep the initial proof scope explicit. Complex projects still
        // render their ordinary canonical output, without trusted reuse.
        if !p.editorial.pinned_media.is_empty()
            || !p.proxies.is_empty()
            || !p.links.is_empty()
            || !p.expr_scripts.is_empty()
            || !p.hooks.is_empty()
            || !p.occluders.is_empty()
            || !p.lights.is_empty()
            || !p.materials.is_empty()
            || p.comp3d.is_some()
            || p.ocio_view_delivery.is_some()
            || p.display_finish.is_some()
            || p.surround_mix.is_some()
            || !p.track_mix.is_empty()
            || p.external_refs()
                .iter()
                .any(|r| r.family || !r.field.starts_with("assets["))
        {
            return Err("canonical reuse dependency profile is not fully bound".into());
        }
        let mut used = BTreeSet::new();
        let mut clip_count = 0usize;
        for c in p.tracks.iter().flat_map(|t| t.clips.iter()) {
            clip_count += 1;
            match &c.source {
                Source::Media{asset}=>{
                    if crate::ext::export_fast::clip_simple(&serde_json::to_value(c).map_err(|e|e.to_string())?).is_none()
                        || crate::ext::reel_edl::unsupported_picture(p,c) || crate::reframe::active(c) {
                        return Err("canonical reuse does not bind complex clip dependencies".into());
                    }
                    used.insert(asset.clone());
                }
                // Truly dependency-free procedural shapes/solids/gradients
                // need no file snapshots. Their complete authored JSON,
                // including ordinary transform/opacity keys, and engine
                // identity are sufficient for the existing chunk manifest.
                Source::Solid{..}|Source::Gradient{..}|Source::Shape{..}=>{
                    if !c.effects.is_empty() || c.mask.is_some() || c.grade_graph.is_some() || c.text_fx.is_some()
                        || c.parent.is_some() || c.props.values().any(|v|!v.expr.is_empty())
                        || p.grade_scopes.clip_has_grade(&c.id) || !p.grade_scopes.timeline.is_empty() {
                        return Err("canonical reuse cannot qualify procedural clip external or linked effects".into());
                    }
                }
                _=>return Err("canonical reuse only binds plain top-level original media or dependency-free procedural shapes".into())
            }
        }
        if clip_count == 0 || used.len() > MAX_SOURCES {
            return Err("canonical reuse original source count exceeds profile".into());
        }
        let mut project = p.clone();
        let mut receipts = Vec::new();
        let mut files = BTreeMap::new();
        let mut bytes = 0u64;
        for id in used {
            crate::guard::check();
            let a = p
                .assets
                .get(&id)
                .ok_or("canonical reuse missing original asset")?;
            let original = absolute(Path::new(&p.resolve(&a.path)))?;
            if !original
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("mp4") || x.eq_ignore_ascii_case("mov"))
            {
                return Err("canonical reuse binds only local regular MOV/MP4 originals".into());
            }
            let end = deadline()?;
            let snapshot = Snapshot::capture(&original, end)?;
            snapshot.verify_original(&original, end)?;
            let fp = snapshot.original_fingerprint();
            bytes = bytes
                .checked_add(fp.stamp.bytes)
                .filter(|n| *n <= MAX_SOURCE_SUM)
                .ok_or("canonical reuse aggregate original byte cap")?;
            let member = snapshot
                .member()
                .to_str()
                .ok_or("private canonical original path is not UTF-8")?
                .to_owned();
            files.insert(member.clone(), (fp.sha256.clone(), fp.stamp.bytes));
            project
                .assets
                .get_mut(&id)
                .ok_or("missing cloned canonical original")?
                .path = member;
            receipts.push(SourceReceipt { original, snapshot });
        }
        let that = Self {
            project,
            receipts,
            files,
        };
        that.verify_current()?;
        Ok(that)
    }
    pub(crate) fn verify_current(&self) -> Result<(), String> {
        for r in &self.receipts {
            let end = deadline()?;
            r.snapshot.verify_snapshot(end)?;
            r.snapshot.verify_original(&r.original, end)?;
        }
        Ok(())
    }
}

struct Part {
    original: PathBuf,
    fingerprint: Fingerprint,
    snapshot: Option<Snapshot>,
}
pub(crate) struct JobParts {
    parts: Vec<Part>,
    pub(crate) expected_frames: u64,
}
impl JobParts {
    pub(crate) fn capture(
        paths: &[String],
        index: &Value,
        require_private: bool,
    ) -> Result<Self, String> {
        let entries = index["chunks"]
            .as_object()
            .filter(|e| e.len() == paths.len())
            .ok_or("verified join missing chunk identity index")?;
        let mut sum = Some(0u64);
        let mut expected_frames = 0u64;
        let mut private = paths.len() <= MAX_JOIN_PARTS;
        for i in 0..paths.len() {
            let e = entries
                .get(&i.to_string())
                .ok_or("verified join missing indexed chunk")?;
            let range = e["range"]
                .as_array()
                .filter(|r| r.len() == 2)
                .ok_or("missing canonical indexed record range")?;
            let start = range[0].as_u64().ok_or("invalid canonical indexed start")?;
            let end = range[1].as_u64().ok_or("invalid canonical indexed end")?;
            let frames = end
                .checked_sub(start)
                .filter(|n| *n > 0)
                .ok_or("invalid canonical indexed frame extent")?;
            if start != expected_frames || e["frames"].as_u64() != Some(frames) {
                return Err("join_unverified: canonical indexed record ranges do not cover exact expected frames".into());
            }
            expected_frames = end;
            let n = e["bytes"]
                .as_u64()
                .ok_or("verified join indexed chunk missing byte length")?;
            private &= n > 0 && n <= MAX_ITEM;
            sum = sum.and_then(|s| s.checked_add(n));
        }
        private &= sum.is_some_and(|n| n <= MAX_JOIN_SUM);
        if require_private && !private {
            return Err("verified bound canonical join exceeds private chunk checkout budget; use smaller delivery ranges".into());
        }
        let mut parts = Vec::with_capacity(paths.len());
        for (i, name) in paths.iter().enumerate() {
            crate::guard::check();
            let original = absolute(Path::new(name))?;
            let entry = entries
                .get(&i.to_string())
                .ok_or("verified join missing indexed chunk")?;
            let snapshot = if private {
                Some(Snapshot::capture(&original, deadline()?)?)
            } else {
                None
            };
            let fingerprint = match &snapshot {
                Some(s) => s.original_fingerprint().clone(),
                None => fresh_chunk(&original)?,
            };
            if entry["bytes"].as_u64() != Some(fingerprint.stamp.bytes)
                || entry["sha256"].as_str() != Some(fingerprint.sha256.as_str())
            {
                return Err(format!("join_unverified: actual canonical chunk {i} bytes differ from the indexed receipt"));
            }
            let actual_path = snapshot.as_ref().map(Snapshot::member).unwrap_or(&original);
            let want = entry["frames"]
                .as_u64()
                .ok_or("missing canonical chunk frame receipt")?;
            let got = fresh_packet_count(actual_path)?;
            if got != want {
                return Err(format!("join_unverified: actual canonical chunk {i} has {got} packets, expected {want} indexed record frames"));
            }
            parts.push(Part {
                original,
                fingerprint,
                snapshot,
            });
        }
        let that = Self {
            parts,
            expected_frames,
        };
        that.verify_current()?;
        Ok(that)
    }
    pub(crate) fn paths(&self) -> Result<Vec<String>, String> {
        self.parts
            .iter()
            .map(|p| {
                p.snapshot
                    .as_ref()
                    .map(Snapshot::member)
                    .unwrap_or(&p.original)
                    .to_str()
                    .map(str::to_owned)
                    .ok_or("canonical chunk join path is not UTF-8".into())
            })
            .collect()
    }
    pub(crate) fn verify_current(&self) -> Result<(), String> {
        for (i, p) in self.parts.iter().enumerate() {
            if let Some(s) = &p.snapshot {
                let end = deadline()?;
                s.verify_snapshot(end)?;
                s.verify_original(&p.original, end).map_err(|e| {
                    format!("join_unverified: canonical chunk {i} source changed: {e}")
                })?;
            } else if !same(&p.fingerprint, &fresh_chunk(&p.original)?) {
                return Err(format!(
                    "join_unverified: canonical chunk {i} changed before publication"
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "verified_job/tests.rs"]
mod tests;
