//! Reviewed opaque stock sequence checkout for native animated CG shots.
//! Every consumed frame is a private streaming SHA-bound snapshot, never a
//! mutable original path reopened after an unrelated identity check.
use super::output_package::SequencePackageSpec;
use super::{
    canonical_dir, check_identity, hash_ok, member, reviewed_manifest, Alpha, Manifest, Row,
    Storage,
};
use crate::{deps::Sha256, effects::Frame};
use serde_json::Value;
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

const MAX_PLATE_BYTES: u64 = 4 << 30;
pub(crate) const MAX_SHOT_FRAMES: usize = 16;

pub(crate) struct ReviewedPlateSequence {
    root: PathBuf,
    digest: String,
    manifest_len: u64,
    manifest: Manifest,
    spec: SequencePackageSpec,
}
impl ReviewedPlateSequence {
    pub(crate) fn open(directory: &Path, digest: &str) -> Result<Self, String> {
        let root = canonical_dir(
            directory
                .to_str()
                .ok_or("invalid UTF-8 reviewed plate directory")?,
        )?;
        let (_, bytes, m) = reviewed_manifest(&root, digest)?;
        let spec = SequencePackageSpec {
            width: m.width,
            height: m.height,
            first_frame: m.first_frame,
            rate_num: m.rate.num,
            rate_den: m.rate.den,
            gamut: m.gamut,
            reference_white_nits: m.reference_white_nits,
            frame_count: m.frames.len(),
        };
        spec.validate()?;
        if m.schema != "kimo.verified-exr-sequence.1"
            || m.transfer != "scene_linear"
            || !matches!(m.storage, Storage::Float32)
            || !matches!(m.alpha, Alpha::Straight | Alpha::Associated)
            || spec.frame_count > MAX_SHOT_FRAMES
            || spec.width > 4096
            || spec.height > 4096
        {
            return Err("registered shot requires 1..16 reviewed FLOAT32 RGBA scene-linear plate frames, explicit alpha and max4096 axes".into());
        }
        let mut total = 0u64;
        for (i, row) in m.frames.iter().enumerate() {
            let frame = spec.first_frame + i as i64;
            if row.frame != frame
                || row.file != format!("frame_{frame:08}.exr")
                || row.bytes == 0
                || !hash_ok(&row.sha256)
            {
                return Err("registered plate requires contiguous canonical reviewed numbered frames and SHA256".into());
            }
            total = total
                .checked_add(row.bytes)
                .filter(|v| *v <= MAX_PLATE_BYTES)
                .ok_or("limit_exceeded: registered shot reviewed original plate bytes (4 GiB)")?;
            let p = member(&root, &row.file)?;
            if crate::proxy::stamp(&p)?.bytes != row.bytes {
                return Err(
                    "registered plate source byte count differs from reviewed manifest".into(),
                );
            }
        }
        Ok(Self {
            root,
            digest: digest.to_owned(),
            manifest_len: bytes.len() as u64,
            manifest: m,
            spec,
        })
    }
    pub(crate) fn spec(&self) -> SequencePackageSpec {
        self.spec
    }
    pub(crate) fn provenance(&self) -> Value {
        // Source manifest describes exact originally reviewed members and
        // per-frame clock without embedding a private staging path.
        serde_json::json!({"directory":self.root,"manifest_sha256":self.digest,"manifest":self.manifest})
    }
    fn row(&self, frame: i64) -> Result<&Row, String> {
        let i = frame
            .checked_sub(self.spec.first_frame)
            .and_then(|v| usize::try_from(v).ok())
            .ok_or("invalid registered shot source frame")?;
        self.manifest
            .frames
            .get(i)
            .filter(|r| r.frame == frame)
            .ok_or_else(|| "registered shot source frame absent".into())
    }
    /// Snapshot one original into the transaction's private scratch and
    /// decode that exact byte identity. Never retain a whole sequence in RAM.
    pub(crate) fn checkout(&self, frame: i64, scratch: &Path) -> Result<Frame, String> {
        let row = self.row(frame)?;
        let source = member(&self.root, &row.file)?;
        let before = crate::proxy::stamp(&source)?;
        if before.bytes != row.bytes {
            return Err("registered plate changed before snapshot".into());
        }
        #[cfg(unix)]
        let mut original = {
            use std::os::unix::fs::OpenOptionsExt;
            fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(&source)
                .map_err(|e| format!("open registered original plate: {e}"))?
        };
        #[cfg(not(unix))]
        let mut original =
            fs::File::open(&source).map_err(|e| format!("open registered original plate: {e}"))?;
        let meta = original.metadata().map_err(|e| e.to_string())?;
        if !meta.is_file() || meta.len() != row.bytes {
            return Err(
                "registered plate source handle does not match reviewed regular file extent".into(),
            );
        }
        let snapshot = scratch.join(format!("plate_{frame:08}.exr"));
        // The enclosing private output stage owns this directory and cleanup;
        // explicit create_new means no accidental stale snapshot reuse.
        let mut staged = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&snapshot)
            .map_err(|e| e.to_string())?;
        struct PrivateFile(PathBuf);
        impl Drop for PrivateFile {
            fn drop(&mut self) {
                let _ = fs::remove_file(&self.0);
            }
        }
        let owner = PrivateFile(snapshot.clone());
        let mut hash = Sha256::new();
        crate::resource_limits::reserve(1 << 20)?;
        let mut buf = vec![0u8; 1 << 20];
        let mut left = row.bytes;
        while left != 0 {
            crate::guard::check();
            let n = original
                .read(&mut buf[..left.min(1 << 20) as usize])
                .map_err(|e| e.to_string())?;
            if n == 0 {
                return Err("registered original plate truncated during snapshot".into());
            }
            hash.update(&buf[..n]);
            staged.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            left -= n as u64;
        }
        if original.read(&mut [0u8; 1]).map_err(|e| e.to_string())? != 0
            || member(&self.root, &row.file)? != source
            || crate::proxy::stamp(&source)? != before
            || hash.finish_hex() != row.sha256
        {
            return Err(
                "registered plate original bytes differ from reviewed SHA256 during snapshot"
                    .into(),
            );
        }
        staged.flush().map_err(|e| e.to_string())?;
        drop(staged);
        drop(original);
        drop(buf);
        let copied = check_identity(&snapshot, row)?;
        let spec = crate::color::exr_channels::SequenceFrameSpec {
            dims: (self.spec.width as usize, self.spec.height as usize),
            gamut: self.spec.gamut,
            white: self.spec.reference_white_nits,
            sample: self.manifest.storage.sample(),
            alpha: self.manifest.alpha.name(),
            source_frame: frame,
            rate: (self.spec.rate_num, self.spec.rate_den),
        };
        let rgba = crate::color::exr_channels::verified_sequence_frame(
            &snapshot,
            &spec,
            usize::try_from(crate::resource_limits::current().memory_bytes).unwrap_or(usize::MAX),
        )?;
        for (i, p) in rgba.d.chunks_exact(4).enumerate() {
            if i % 65536 == 0 {
                crate::guard::check();
            }
            if p[3] != 1. {
                return Err(
                    "registered shot original plate alpha must be exactly one everywhere".into(),
                );
            }
        }
        let after = check_identity(&snapshot, row)?;
        if copied.stamp != after.stamp {
            return Err("registered private plate snapshot changed during decode".into());
        }
        drop(owner);
        if fs::symlink_metadata(&snapshot).is_ok() {
            return Err("could not remove private plate snapshot before publication".into());
        }
        Ok(rgba)
    }
    /// Called by the output transaction at the final prepublish boundary,
    /// after all actual output frames/manifest have been verified.
    pub(crate) fn verify_originals(&self) -> Result<(), String> {
        for row in &self.manifest.frames {
            crate::guard::check();
            check_identity(&member(&self.root, &row.file)?, row)?;
        }
        let p = member(&self.root, "manifest.json")?;
        let h = crate::proxy::fingerprint(&p)?;
        if h.sha256 != self.digest || h.stamp.bytes != self.manifest_len {
            return Err("registered shot reviewed manifest changed before publication".into());
        }
        Ok(())
    }
}
