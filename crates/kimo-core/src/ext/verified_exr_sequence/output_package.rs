//! Common verified FLOAT32 scene-linear sequence package transaction.
//! Native CGI shot and chromatic picture producers share canonical naming,
//! reviewed clock/raster, decoded-word verification, and atomic no-replace
//! publication. Never accept arbitrary path names from a producer.
use super::{
    hash_frame, hash_ok, member, Alpha, Manifest, Rate, Row, Storage, MAX_FRAME, MAX_JSON,
    MAX_ROWS, MAX_TOTAL,
};
use crate::ext::verified_project_package as publish;
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const MAX_PROVENANCE: u64 = 32 << 20;
static NEXT: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct SequencePackageSpec {
    pub width: u32,
    pub height: u32,
    pub first_frame: i64,
    pub rate_num: i64,
    pub rate_den: i64,
    pub gamut: usize,
    pub reference_white_nits: f64,
    pub frame_count: usize,
}
impl SequencePackageSpec {
    pub(crate) fn validate(self) -> Result<(), String> {
        if !(1..=MAX_ROWS).contains(&self.frame_count)
            || self.first_frame < 0
            || self
                .first_frame
                .checked_add(self.frame_count as i64)
                .is_none_or(|v| v > MAX_FRAME)
            || !(1..=8192).contains(&self.width)
            || !(1..=8192).contains(&self.height)
            || self.gamut > 4
            || !self.reference_white_nits.is_finite()
            || !(1. ..=10000.).contains(&self.reference_white_nits)
            || self.rate_num <= 0
            || self.rate_den <= 0
        {
            return Err(
                "invalid verified output sequence extent, numbering, scene-linear color or rate"
                    .into(),
            );
        }
        let r = crate::ext::reel_edl::exact_rate(self.rate_num as f64 / self.rate_den as f64)?;
        if r.num != self.rate_num || r.den != self.rate_den {
            return Err("verified output sequence requires canonical exact rational FPS".into());
        }
        let pixels = u64::from(self.width) * u64::from(self.height);
        if pixels > crate::resource_limits::current().max_pixels
            || pixels
                .checked_mul(16)
                .and_then(|n| n.checked_mul(self.frame_count as u64))
                .is_none_or(|n| n > MAX_TOTAL)
        {
            return Err("limit_exceeded: verified output sequence decoded raster bytes".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct OutputFrameReceipt {
    pub frame: i64,
    pub file: String,
    pub bytes: u64,
    pub sha256: String,
    pub straight_rgba_f32le_sha256: String,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct SequencePackageReceipt {
    pub directory: PathBuf,
    pub manifest_sha256: String,
    pub provenance_sha256: String,
    pub frames: Vec<OutputFrameReceipt>,
    pub parent_directory_synced: bool,
}

pub(crate) struct OutputSequence {
    destination: PathBuf,
    stage: PathBuf,
    spec: SequencePackageSpec,
    alpha: Alpha,
    require_opaque: bool,
    rows: Vec<OutputFrameReceipt>,
    bytes: u64,
    published: bool,
}
impl Drop for OutputSequence {
    fn drop(&mut self) {
        if !self.published {
            let _ = fs::remove_dir_all(&self.stage);
        }
    }
}

fn missing(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Err("verified output sequence destination or staged member already exists".into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

/// Stream bounded JSON to a private new file; a huge provenance object may
/// not cause an unbounded serialized buffer allocation or unbounded write.
struct LimitedWrite<W> {
    inner: W,
    remaining: u64,
}
impl<W: Write> Write for LimitedWrite<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() as u64 > self.remaining {
            return Err(io::Error::other(
                "verified output sequence JSON exceeds byte limit",
            ));
        }
        let n = self.inner.write(data)?;
        self.remaining -= n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}
fn write_json(value: &impl Serialize, path: &Path, limit: u64) -> Result<String, String> {
    let file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    let mut out = LimitedWrite {
        inner: io::BufWriter::new(file),
        remaining: limit,
    };
    serde_json::to_writer_pretty(&mut out, value).map_err(|e| e.to_string())?;
    out.write_all(b"\n")
        .and_then(|_| out.flush())
        .map_err(|e| e.to_string())?;
    out.inner.get_ref().sync_all().map_err(|e| e.to_string())?;
    drop(out);
    Ok(crate::proxy::fingerprint(path)?.sha256)
}

impl OutputSequence {
    /// Existing opaque straight contract; never admit partial alpha here.
    pub(crate) fn new(destination: &Path, spec: SequencePackageSpec) -> Result<Self, String> {
        Self::create(destination, spec, Alpha::Straight, true)
    }
    /// Explicit straight picture retaining physical, possibly nonopaque
    /// alpha and hidden signed/HDR RGB. A producer must supply its exact
    /// straight word digest; the ordinary verified reader must reproduce
    /// it, without weakening the existing opaque constructor.
    pub(crate) fn new_straight_preserving_alpha(
        destination: &Path,
        spec: SequencePackageSpec,
    ) -> Result<Self, String> {
        Self::create(destination, spec, Alpha::Straight, false)
    }
    /// Explicit associated transparent picture. The ordinary verified
    /// decoder must be able to unassociate every pixel to finite straight
    /// FLOAT words within its representable range (zero-alpha emission and overflow are refused).
    /// Producer supplies the expected decoded straight word hash.
    pub(crate) fn new_associated(
        destination: &Path,
        spec: SequencePackageSpec,
    ) -> Result<Self, String> {
        Self::create(destination, spec, Alpha::Associated, false)
    }
    fn create(
        destination: &Path,
        spec: SequencePackageSpec,
        alpha: Alpha,
        require_opaque: bool,
    ) -> Result<Self, String> {
        if !cfg!(any(target_os = "linux", windows)) {
            return Err(
                "verified output sequence atomic no-replace publication requires Windows/Linux"
                    .into(),
            );
        }
        spec.validate()?;
        if !destination.is_absolute() || destination.to_str().is_none_or(|s| s.len() > 4096) {
            return Err(
                "verified output sequence needs an explicit absolute UTF-8 destination directory"
                    .into(),
            );
        }
        let parent = destination
            .parent()
            .ok_or("missing verified output sequence parent")?;
        let name = destination
            .file_name()
            .ok_or("missing verified output sequence directory name")?;
        if !fs::symlink_metadata(parent)
            .map_err(|e| e.to_string())?
            .file_type()
            .is_dir()
        {
            return Err("verified output sequence parent must be a real directory".into());
        }
        let parent = parent.canonicalize().map_err(|e| e.to_string())?;
        let destination = parent.join(name);
        missing(&destination)?;
        crate::resource_limits::reserve(spec.frame_count.saturating_mul(8192))?;
        for _ in 0..64 {
            let stage = parent.join(format!(
                ".kimo-verified-sequence-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&stage) {
                Ok(()) => {
                    return Ok(Self {
                        destination,
                        stage,
                        spec,
                        alpha,
                        require_opaque,
                        rows: Vec::with_capacity(spec.frame_count),
                        bytes: 0,
                        published: false,
                    })
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("verified output sequence private stage: {e}")),
            }
        }
        Err("could not allocate verified output sequence private staging directory".into())
    }
    pub(crate) fn stage(&self) -> &Path {
        &self.stage
    }
    fn next_name(&self, frame: i64) -> Result<String, String> {
        if self.rows.len() >= self.spec.frame_count
            || frame != self.spec.first_frame + self.rows.len() as i64
        {
            return Err(
                "verified output sequence requires contiguous canonical frame production order"
                    .into(),
            );
        }
        Ok(format!("frame_{frame:08}.exr"))
    }
    pub(crate) fn frame_path(&self, frame: i64) -> Result<PathBuf, String> {
        let path = self.stage.join(self.next_name(frame)?);
        missing(&path)?;
        Ok(path)
    }
    /// Verify actual authored output with the exact native reader used by
    /// timeline ingest. The optional producer word hash may be computed
    /// while streaming each row; the reopened words must match it exactly.
    pub(crate) fn record_frame(
        &mut self,
        frame: i64,
        expected_f32le_sha256: Option<&str>,
    ) -> Result<OutputFrameReceipt, String> {
        let file = self.next_name(frame)?;
        let path = member(&self.stage, &file)?;
        if expected_f32le_sha256.is_some_and(|v| !hash_ok(v))
            || (!self.require_opaque && expected_f32le_sha256.is_none())
        {
            return Err(
                "invalid or missing verified output sequence producer FLOAT32 SHA256".into(),
            );
        }
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .and_then(|f| f.sync_all())
            .map_err(|e| e.to_string())?;
        let before = crate::proxy::fingerprint(&path)?;
        let bytes = self
            .bytes
            .checked_add(before.stamp.bytes)
            .filter(|v| *v <= MAX_TOTAL)
            .ok_or("limit_exceeded: verified output sequence encoded bytes")?;
        if before.stamp.bytes == 0 {
            return Err("verified output sequence produced an empty frame".into());
        }
        let spec = crate::color::exr_channels::SequenceFrameSpec {
            dims: (self.spec.width as usize, self.spec.height as usize),
            gamut: self.spec.gamut,
            white: self.spec.reference_white_nits,
            sample: Storage::Float32.sample(),
            alpha: self.alpha.name(),
            source_frame: frame,
            rate: (self.spec.rate_num, self.spec.rate_den),
        };
        let rgba = crate::color::exr_channels::verified_sequence_frame(
            &path,
            &spec,
            usize::try_from(crate::resource_limits::current().memory_bytes).unwrap_or(usize::MAX),
        )?;
        for (i, p) in rgba.d.chunks_exact(4).enumerate() {
            if i % 65536 == 0 {
                crate::guard::check();
            }
            if self.require_opaque && p[3] != 1. {
                return Err("verified opaque picture sequence produced nonopaque alpha".into());
            }
        }
        let raw = hash_frame(&rgba);
        drop(rgba);
        if expected_f32le_sha256.is_some_and(|v| v != raw) {
            return Err(
                "verified output sequence decoded FLOAT32 words disagree with producer".into(),
            );
        }
        let after = crate::proxy::fingerprint(&path)?;
        if before.sha256 != after.sha256 || before.stamp != after.stamp {
            return Err("verified output sequence staged frame changed during reopen".into());
        }
        let receipt = OutputFrameReceipt {
            frame,
            file,
            bytes: after.stamp.bytes,
            sha256: after.sha256,
            straight_rgba_f32le_sha256: raw,
        };
        self.bytes = bytes;
        self.rows.push(receipt.clone());
        Ok(receipt)
    }
    pub(crate) fn finish(self, provenance: Value) -> Result<SequencePackageReceipt, String> {
        self.finish_checked(provenance, || Ok(()))
    }

    /// Optional original-source recheck at the last disposition boundary,
    /// after the staged outputs and manifest have been verified and synced.
    pub(crate) fn finish_checked(
        mut self,
        provenance: Value,
        check_originals: impl FnOnce() -> Result<(), String>,
    ) -> Result<SequencePackageReceipt, String> {
        if self.rows.len() != self.spec.frame_count || !provenance.is_object() {
            return Err("incomplete verified output sequence or invalid provenance object".into());
        }
        // Any lane input snapshots and intermediate files must be removed
        // before publication. No unreviewed extra member may leak.
        let mut names: BTreeSet<_> = self.rows.iter().map(|r| r.file.as_str()).collect();
        for entry in fs::read_dir(&self.stage).map_err(|e| e.to_string())? {
            crate::guard::check();
            let e = entry.map_err(|e| e.to_string())?;
            let name = e.file_name();
            if !name.to_str().is_some_and(|s| names.remove(s))
                || !e.file_type().map_err(|e| e.to_string())?.is_file()
            {
                return Err("verified output sequence stage contains an unexpected member or private scratch".into());
            }
        }
        if !names.is_empty() {
            return Err("verified output sequence stage is missing recorded frames".into());
        }
        // Re-check actual output bytes after all producers have returned.
        for row in &self.rows {
            crate::guard::check();
            let p = member(&self.stage, &row.file)?;
            let f = crate::proxy::fingerprint(&p)?;
            if f.sha256 != row.sha256 || f.stamp.bytes != row.bytes {
                return Err(
                    "verified output sequence staged member changed before publication".into(),
                );
            }
        }
        let m = Manifest {
            schema: "kimo.verified-exr-sequence.1".into(),
            width: self.spec.width,
            height: self.spec.height,
            first_frame: self.spec.first_frame,
            rate: Rate {
                num: self.spec.rate_num,
                den: self.spec.rate_den,
            },
            transfer: "scene_linear".into(),
            gamut: self.spec.gamut,
            reference_white_nits: self.spec.reference_white_nits,
            alpha: self.alpha,
            storage: Storage::Float32,
            frames: self
                .rows
                .iter()
                .map(|r| Row {
                    frame: r.frame,
                    file: r.file.clone(),
                    bytes: r.bytes,
                    sha256: r.sha256.clone(),
                })
                .collect(),
        };
        let provenance_sha256 = write_json(
            &provenance,
            &self.stage.join("provenance.json"),
            MAX_PROVENANCE,
        )?;
        let manifest_sha256 = write_json(&m, &self.stage.join("manifest.json"), MAX_JSON as u64)?;
        // Reuse the same exact manifest wire parser as the verified importer.
        let (_, _, reopened) = super::reviewed_manifest(&self.stage, &manifest_sha256)?;
        if reopened.frames.len() != self.rows.len() || reopened.first_frame != self.spec.first_frame
        {
            return Err("verified output sequence manifest changed on reopen".into());
        }
        crate::guard::check();
        publish::sync_dir(&self.stage)?;
        crate::guard::check();
        check_originals()?;
        crate::guard::check();
        publish::publish(&self.stage, &self.destination)?;
        self.published = true;
        // As with existing package publisher, do not report a post-commit
        // directory sync failure as an uncommitted/retryable publication.
        let parent_directory_synced = cfg!(unix)
            && self
                .destination
                .parent()
                .is_some_and(|p| publish::sync_dir(p).is_ok());
        Ok(SequencePackageReceipt {
            directory: self.destination.clone(),
            manifest_sha256,
            provenance_sha256,
            frames: std::mem::take(&mut self.rows),
            parent_directory_synced,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use exr::prelude::{
        Encoding, Image, Layer, LayerAttributes, SpecificChannels, Vec2, WritableImage,
    };
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let p = std::env::temp_dir().join(format!(
                "kimo-verified-output-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&p).unwrap();
            Self(p.canonicalize().unwrap())
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn spec() -> SequencePackageSpec {
        SequencePackageSpec {
            width: 1,
            height: 1,
            first_frame: 101,
            rate_num: 24000,
            rate_den: 1001,
            gamut: 0,
            reference_white_nits: 100.,
            frame_count: 1,
        }
    }
    fn exr(path: &Path, alpha: f32) {
        exr_mode(path, alpha, "straight")
    }
    fn exr_mode(path: &Path, alpha: f32, tag: &str) {
        use exr::meta::attribute::{AttributeValue, Chromaticities, Text};
        let mut attr = LayerAttributes::named("joint-picture");
        attr.white_luminance = Some(100.);
        attr.other.insert(
            Text::from("kimoAlphaMode"),
            AttributeValue::Text(Text::from(tag)),
        );
        let layer = Layer::new(
            (1, 1),
            attr,
            Encoding::SMALL_FAST_LOSSLESS,
            SpecificChannels::rgba(|_: Vec2<usize>| (-0.0f32, -2.0f32, 8.0f32, alpha)),
        );
        let mut image = Image::from_layer(layer);
        image.attributes.chromaticities = Some(Chromaticities {
            red: Vec2(0.64, 0.33),
            green: Vec2(0.30, 0.60),
            blue: Vec2(0.15, 0.06),
            white: Vec2(0.3127, 0.329),
        });
        image.write().non_parallel().to_file(path).unwrap();
    }
    #[test]
    fn shared_sequence_package_roundtrips_exact_opaque_words_and_manifest() {
        let d = Temp::new();
        let dest = d.0.join("published");
        let mut o = OutputSequence::new(&dest, spec()).unwrap();
        assert!(o.frame_path(102).is_err());
        let p = o.frame_path(101).unwrap();
        exr(&p, 1.);
        let raw = hash_frame(&crate::effects::Frame {
            w: 1,
            h: 1,
            d: vec![-0.0, -2., 8., 1.],
        });
        let row = o.record_frame(101, Some(&raw)).unwrap();
        assert_eq!(row.straight_rgba_f32le_sha256, raw);
        assert!(o.frame_path(101).is_err());
        let result = o.finish(serde_json::json!({"scope":"unit test"})).unwrap();
        assert_eq!(result.frames[0].sha256, row.sha256);
        let (_, _, m) = super::super::reviewed_manifest(&dest, &result.manifest_sha256).unwrap();
        assert_eq!(m.first_frame, 101);
        assert_eq!((m.rate.num, m.rate.den), (24000, 1001));
        assert_eq!(m.alpha, Alpha::Straight);
        assert_eq!(m.frames[0].file, "frame_00000101.exr");
        assert_eq!(fs::read_dir(&dest).unwrap().count(), 3);
        assert!(OutputSequence::new(&dest, spec()).is_err());
    }
    #[test]
    fn associated_package_validates_nonopaque_straight_reopen_hash_without_weakening_opaque() {
        let d = Temp::new();
        let dest = d.0.join("associated");
        let raw = hash_frame(&crate::effects::Frame {
            w: 1,
            h: 1,
            d: vec![-0.0, -4., 16., 0.5],
        });
        let mut o = OutputSequence::new_associated(&dest, spec()).unwrap();
        let p = o.frame_path(101).unwrap();
        exr_mode(&p, 0.5, "associated");
        assert!(o.record_frame(101, None).is_err());
        assert_eq!(
            o.record_frame(101, Some(&raw))
                .unwrap()
                .straight_rgba_f32le_sha256,
            raw
        );
        let result = o
            .finish(serde_json::json!({"scope":"explicit transparent associated"}))
            .unwrap();
        let (_, _, manifest) =
            super::super::reviewed_manifest(&dest, &result.manifest_sha256).unwrap();
        assert_eq!(manifest.alpha, Alpha::Associated);
        for (i, alpha, tag) in [
            (0, 0.5, "straight"),
            (1, 0., "associated"),
            (2, f32::from_bits(1), "associated"),
        ] {
            let refused = d.0.join(format!("refused-{i}"));
            let mut o = OutputSequence::new_associated(&refused, spec()).unwrap();
            exr_mode(&o.frame_path(101).unwrap(), alpha, tag);
            assert!(o.record_frame(101, Some(&raw)).is_err());
            drop(o);
            assert!(!refused.exists());
        }
    }

    #[test]
    fn explicit_straight_transparent_package_preserves_hidden_words_and_still_checks_digest() {
        let d = Temp::new();
        for (i, alpha) in [0.5, 0.0].into_iter().enumerate() {
            let dest = d.0.join(format!("straight-{i}"));
            let mut o = OutputSequence::new_straight_preserving_alpha(&dest, spec()).unwrap();
            let p = o.frame_path(101).unwrap();
            exr(&p, alpha);
            let raw = hash_frame(&crate::effects::Frame {
                w: 1,
                h: 1,
                d: vec![-0.0, -2., 8., alpha],
            });
            assert!(o.record_frame(101, None).is_err());
            let wrong = "0".repeat(64);
            assert!(o.record_frame(101, Some(&wrong)).is_err());
            assert_eq!(
                o.record_frame(101, Some(&raw))
                    .unwrap()
                    .straight_rgba_f32le_sha256,
                raw
            );
            let r = o
                .finish(serde_json::json!({"scope":"explicit transparent straight"}))
                .unwrap();
            let (_, _, m) = super::super::reviewed_manifest(&dest, &r.manifest_sha256).unwrap();
            assert_eq!(m.alpha, Alpha::Straight);
        }
        for (i, alpha, tag) in [
            (0, -0.1, "straight"),
            (1, 1.1, "straight"),
            (2, 0.5, "associated"),
        ] {
            let dest = d.0.join(format!("bad-straight-{i}"));
            let mut o = OutputSequence::new_straight_preserving_alpha(&dest, spec()).unwrap();
            exr_mode(&o.frame_path(101).unwrap(), alpha, tag);
            let raw = hash_frame(&crate::effects::Frame {
                w: 1,
                h: 1,
                d: vec![-0.0, -2., 8., alpha],
            });
            assert!(o.record_frame(101, Some(&raw)).is_err());
            drop(o);
            assert!(!dest.exists());
        }
        // Preserve the old opaque semantics even for correct raw digest.
        let dest = d.0.join("old-opaque");
        let mut o = OutputSequence::new(&dest, spec()).unwrap();
        exr(&o.frame_path(101).unwrap(), 0.5);
        let raw = hash_frame(&crate::effects::Frame {
            w: 1,
            h: 1,
            d: vec![-0.0, -2., 8., 0.5],
        });
        assert!(o
            .record_frame(101, Some(&raw))
            .unwrap_err()
            .contains("opaque picture"));
        drop(o);
        assert!(!dest.exists());
    }

    #[test]
    fn package_refuses_partial_changed_or_hidden_stage_without_publication() {
        let d = Temp::new();
        let dest = d.0.join("refused");
        for kind in [
            "partial-alpha",
            "wrong-raw-hash",
            "modified-after-record",
            "private-scratch",
            "original-recheck",
        ] {
            let mut o = OutputSequence::new(&dest, spec()).unwrap();
            let stage = o.stage().to_owned();
            let p = o.frame_path(101).unwrap();
            exr(&p, if kind == "partial-alpha" { 0.5 } else { 1. });
            if kind == "partial-alpha" || kind == "wrong-raw-hash" {
                let want = kind
                    .eq("wrong-raw-hash")
                    .then_some("0000000000000000000000000000000000000000000000000000000000000000");
                assert!(o.record_frame(101, want).is_err());
                drop(o);
            } else {
                o.record_frame(101, None).unwrap();
                if kind == "modified-after-record" {
                    fs::OpenOptions::new()
                        .append(true)
                        .open(&p)
                        .unwrap()
                        .write_all(b"changed")
                        .unwrap();
                } else if kind == "private-scratch" {
                    fs::create_dir(o.stage().join("scratch")).unwrap();
                }
                if kind == "original-recheck" {
                    assert!(o
                        .finish_checked(
                            serde_json::json!({}),
                            || Err("late original change".into())
                        )
                        .is_err());
                } else {
                    assert!(o.finish(serde_json::json!({})).is_err());
                }
            }
            assert!(!dest.exists(), "{kind}");
            assert!(!stage.exists(), "{kind}");
        }
    }
}
