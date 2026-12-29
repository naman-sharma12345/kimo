//! Reviewed opaque stock sequence checkout for native animated CG shots.
//! Every consumed frame is a private streaming SHA-bound snapshot, never a
//! mutable original path reopened after an unrelated identity check.
use super::output_package::SequencePackageSpec;
use super::{
    Alpha, MAX_JSON, Manifest, Row, Storage, canonical_dir, hash_ok, member, parse_manifest,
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

// Equivalent bounded regular-handle discipline to certified native media
// seek. No pathname rehash may follow a swapped FIFO or Windows reparse
// point, and no byte read can extend beyond the reviewed extent plus one.
fn reject_reparse(meta: &fs::Metadata) -> Result<(), String> {
    if meta.file_type().is_symlink() {
        return Err("registered shot refuses symlink inputs".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err("registered shot refuses reparse-point inputs".into());
        }
    }
    Ok(())
}
fn regular_stamp(meta: &fs::Metadata, limit: u64) -> Result<crate::proxy::Stamp, String> {
    reject_reparse(meta)?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > limit {
        return Err("registered shot requires a bounded regular nonsymlink input".into());
    }
    let t = meta
        .modified()
        .map_err(|e| e.to_string())?
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?;
    Ok(crate::proxy::Stamp {
        bytes: meta.len(),
        modified_ns: t.as_nanos().to_string(),
    })
}
pub(crate) fn path_stamp(path: &Path, limit: u64) -> Result<crate::proxy::Stamp, String> {
    regular_stamp(
        &fs::symlink_metadata(path).map_err(|e| e.to_string())?,
        limit,
    )
}
fn reviewed_member(root: &Path, name: &str, limit: u64) -> Result<PathBuf, String> {
    let raw = root.join(name);
    path_stamp(&raw, limit)?;
    // Existing canonical-member validation prevents escaping the reviewed
    // directory. Open the original name, not a resolved symlink target.
    member(root, name)?;
    Ok(raw)
}
pub(crate) fn bounded_fingerprint(
    path: &Path,
    expected: u64,
    limit: u64,
    output: Option<&mut dyn Write>,
) -> Result<crate::proxy::Fingerprint, String> {
    bounded_fingerprint_with_handle(path, expected, limit, output, &|_| Ok(()))
}
// The strict stereo profiles opt in to validating the ACTUAL handle
// supplying every streamed original byte, rather than re-opening its
// filename before/after an unrelated read. Ordinary consumers are
// unchanged and call the same bounded reader with a no-op hook.
fn bounded_fingerprint_with_handle(
    path: &Path,
    expected: u64,
    limit: u64,
    mut output: Option<&mut dyn Write>,
    check_handle: &dyn Fn(&fs::File) -> Result<(), String>,
) -> Result<crate::proxy::Fingerprint, String> {
    if expected == 0 || expected > limit {
        return Err("registered shot bounded source extent is invalid".into());
    }
    let before = path_stamp(path, limit)?;
    if before.bytes != expected {
        return Err("registered original plate size differs from reviewed extent".into());
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let mut file = options.open(path).map_err(|e| e.to_string())?;
    if regular_stamp(&file.metadata().map_err(|e| e.to_string())?, limit)? != before {
        return Err("registered shot source changed while opening regular handle".into());
    }
    check_handle(&file)?;
    crate::resource_limits::reserve(1 << 20)?;
    let mut buf = vec![0u8; 1 << 20];
    let mut hash = Sha256::new();
    let mut left = expected;
    while left > 0 {
        crate::guard::check();
        let n = file
            .read(&mut buf[..left.min(1 << 20) as usize])
            .map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("registered shot source truncated during bounded read".into());
        }
        hash.update(&buf[..n]);
        if let Some(dest) = output.as_deref_mut() {
            dest.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        }
        left -= n as u64;
    }
    if file.read(&mut [0u8; 1]).map_err(|e| e.to_string())? != 0
        || regular_stamp(&file.metadata().map_err(|e| e.to_string())?, limit)? != before
        || path_stamp(path, limit)? != before
    {
        return Err("registered shot source grew or changed during bounded read".into());
    }
    check_handle(&file)?;
    Ok(crate::proxy::Fingerprint {
        stamp: before,
        sha256: hash.finish_hex(),
    })
}
fn check_row(
    path: &Path,
    row: &Row,
    output: Option<&mut dyn Write>,
) -> Result<crate::proxy::Fingerprint, String> {
    check_row_with_handle(path, row, output, &|_| Ok(()))
}
fn check_row_with_handle(
    path: &Path,
    row: &Row,
    output: Option<&mut dyn Write>,
    check_handle: &dyn Fn(&fs::File) -> Result<(), String>,
) -> Result<crate::proxy::Fingerprint, String> {
    let f =
        bounded_fingerprint_with_handle(path, row.bytes, MAX_PLATE_BYTES, output, check_handle)?;
    if f.sha256 != row.sha256 {
        return Err("registered plate original bytes differ from reviewed SHA256".into());
    }
    Ok(f)
}
fn read_manifest(root: &Path, digest: &str) -> Result<(u64, Manifest), String> {
    if !hash_ok(digest) {
        return Err("manifest_sha256 requires 64 lowercase hex digits".into());
    }
    let path = reviewed_member(root, "manifest.json", MAX_JSON as u64)?;
    let count = path_stamp(&path, MAX_JSON as u64)?.bytes;
    crate::resource_limits::reserve(count as usize * 6)?;
    let mut bytes = Vec::with_capacity(count as usize);
    let f = bounded_fingerprint(&path, count, MAX_JSON as u64, Some(&mut bytes))?;
    if f.sha256 != digest {
        return Err("reviewed registered plate manifest SHA256 mismatch".into());
    }
    Ok((count, parse_manifest(&bytes)?))
}

pub(crate) struct ReviewedPlateSequence {
    root: PathBuf,
    digest: String,
    manifest_len: u64,
    manifest: Manifest,
    spec: SequencePackageSpec,
}
impl ReviewedPlateSequence {
    pub(crate) fn open(directory: &Path, digest: &str) -> Result<Self, String> {
        Self::open_profile(directory, digest, MAX_SHOT_FRAMES)
    }
    // Moving plate insert is a different consumer from the opaque CG
    // shot checkout. Preserve the original shot's extent and alpha gate.
    pub(crate) fn open_insert(directory: &Path, digest: &str) -> Result<Self, String> {
        Self::open_profile(directory, digest, 120)
    }
    fn open_profile(directory: &Path, digest: &str, max_frames: usize) -> Result<Self, String> {
        reject_reparse(&fs::symlink_metadata(directory).map_err(|e| e.to_string())?)?;
        let root = canonical_dir(
            directory
                .to_str()
                .ok_or("invalid UTF-8 reviewed plate directory")?,
        )?;
        let (manifest_len, m) = read_manifest(&root, digest)?;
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
            || spec.frame_count > max_frames
            || spec.width > 4096
            || spec.height > 4096
        {
            return Err(format!(
                "registered shot requires 1..{max_frames} reviewed FLOAT32 RGBA scene-linear plate frames, explicit alpha and max4096 axes"
            ));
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
            let p = reviewed_member(&root, &row.file, MAX_PLATE_BYTES)?;
            if path_stamp(&p, MAX_PLATE_BYTES)?.bytes != row.bytes {
                return Err(
                    "registered plate source byte count differs from reviewed manifest".into(),
                );
            }
        }
        Ok(Self {
            root,
            digest: digest.to_owned(),
            manifest_len,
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
        self.checkout_profile(frame, scratch, true, &|_| Ok(()))
    }
    pub(crate) fn insert_checkout(&self, frame: i64) -> Result<Frame, String> {
        self.insert_checkout_with_handle(frame, &|_| Ok(()))
    }
    pub(crate) fn insert_checkout_with_handle(
        &self,
        frame: i64,
        check_handle: &dyn Fn(&fs::File) -> Result<(), String>,
    ) -> Result<Frame, String> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        struct Stage(PathBuf);
        impl Drop for Stage {
            fn drop(&mut self) {
                let _ = fs::remove_dir(&self.0);
            }
        }
        for _ in 0..64 {
            crate::guard::check();
            let p = std::env::temp_dir().join(format!(
                "kimo-insert-frame-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let mut b = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                b.mode(0o700);
            }
            match b.create(&p) {
                Ok(()) => {
                    let stage = Stage(p);
                    let f = self.checkout_profile(frame, &stage.0, false, check_handle)?;
                    return Ok(f);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("create private moving insert checkout: {e}")),
            }
        }
        Err("could not allocate unique private moving insert checkout".into())
    }
    // Exact ordered manifest members, already canonical validated and
    // checked against original path/file extent during open_profile.
    pub(crate) fn member_names(&self) -> impl Iterator<Item = &str> {
        self.manifest.frames.iter().map(|r| r.file.as_str())
    }
    pub(crate) fn member_path(&self, i: usize) -> Result<PathBuf, String> {
        let r = self
            .manifest
            .frames
            .get(i)
            .ok_or("moving insert member index outside reviewed sequence")?;
        reviewed_member(&self.root, &r.file, MAX_PLATE_BYTES)
    }
    fn checkout_profile(
        &self,
        frame: i64,
        scratch: &Path,
        opaque: bool,
        check_handle: &dyn Fn(&fs::File) -> Result<(), String>,
    ) -> Result<Frame, String> {
        let row = self.row(frame)?;
        let source = reviewed_member(&self.root, &row.file, MAX_PLATE_BYTES)?;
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
        check_row_with_handle(&source, row, Some(&mut staged), check_handle)?;
        staged.flush().map_err(|e| e.to_string())?;
        drop(staged);
        let copied = check_row(&snapshot, row, None)?;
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
            if opaque && p[3] != 1. {
                return Err(
                    "registered shot original plate alpha must be exactly one everywhere".into(),
                );
            }
        }
        let after = check_row(&snapshot, row, None)?;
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
        self.verify_originals_with_handles(&|_, _| Ok(()))
    }
    // Physical-pin index zero is the manifest, followed by canonical
    // frame identities in manifest order. The hook sees the handle that
    // actually supplies the full original SHA256 stream.
    pub(crate) fn verify_originals_with_handles(
        &self,
        check_handle: &dyn Fn(usize, &fs::File) -> Result<(), String>,
    ) -> Result<(), String> {
        for (i, row) in self.manifest.frames.iter().enumerate() {
            crate::guard::check();
            check_row_with_handle(
                &reviewed_member(&self.root, &row.file, MAX_PLATE_BYTES)?,
                row,
                None,
                &|f| check_handle(i + 1, f),
            )?;
        }
        let p = reviewed_member(&self.root, "manifest.json", MAX_JSON as u64)?;
        let h =
            bounded_fingerprint_with_handle(&p, self.manifest_len, MAX_JSON as u64, None, &|f| {
                check_handle(0, f)
            })?;
        if h.sha256 != self.digest || h.stamp.bytes != self.manifest_len {
            return Err("registered shot reviewed manifest changed before publication".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let dir = std::env::temp_dir().join(format!(
                "kimo-bounded-plate-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn bounded_regular_snapshot_hashes_only_reviewed_extent() {
        let d = Temp::new();
        let p = d.0.join("source.exr");
        fs::write(&p, b"registered input bytes").unwrap();
        let content = b"registered input bytes".to_vec();
        let mut staged = Vec::new();
        let f = bounded_fingerprint(&p, content.len() as u64, 1024, Some(&mut staged)).unwrap();
        assert_eq!(staged, content);
        assert_eq!(f.sha256, crate::deps::sha256_hex(&content));
        assert!(bounded_fingerprint(&p, content.len() as u64 - 1, 1024, None).is_err());
        assert!(bounded_fingerprint(&p, content.len() as u64 + 1, 1024, None).is_err());
        assert!(bounded_fingerprint(&p, content.len() as u64, 1, None).is_err());
    }
    #[cfg(unix)]
    #[test]
    fn bounded_plate_source_never_follows_symlink_or_fifo() {
        use std::os::unix::{ffi::OsStrExt, fs::symlink};
        let d = Temp::new();
        let regular = d.0.join("regular.exr");
        let link = d.0.join("swapped-link.exr");
        let fifo = d.0.join("swapped-fifo.exr");
        fs::write(&regular, b"x").unwrap();
        symlink(&regular, &link).unwrap();
        let c = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert!(bounded_fingerprint(&link, 1, 1024, None).is_err());
        assert!(bounded_fingerprint(&fifo, 1, 1024, None).is_err());
    }
}
