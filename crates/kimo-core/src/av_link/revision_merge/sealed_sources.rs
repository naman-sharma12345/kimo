//! Private, bounded original proof for the reviewed merge only. A native
//! picture or PCM clock probe must consume the exact bytes in the reviewed pin,
//! not a pathname that may be replaced between independent probe opens.
use super::*;
use std::{
    fs::File,
    io::Write,
    sync::atomic::{AtomicU64, Ordering},
};

const MAX_TOTAL_ORIGINAL_BYTES: u64 = 4 << 30;
const BLOCK: usize = 1 << 20;

struct Original {
    id: String,
    authored: PathBuf,
    canonical: PathBuf,
    extension: String,
    sha: String,
    bytes: u64,
}

fn stamp_matches(a: &fs::Metadata, b: &fs::Metadata) -> Result<bool, String> {
    Ok(regular(a)
        && regular(b)
        && a.len() == b.len()
        && a.modified().map_err(|e| e.to_string())? == b.modified().map_err(|e| e.to_string())?)
}

// Both the initial hash/copy and final recheck are bounded by the reviewed
// byte extent, not the size of whatever happens to occupy the original path.
fn hash_copy(
    path: &Path,
    bytes: u64,
    expected: &str,
    mut dest: Option<&mut File>,
) -> Result<(), String> {
    let before = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !regular(&before) || before.len() != bytes || bytes == 0 || bytes > MAX_TOTAL_ORIGINAL_BYTES
    {
        return Err("pinned original identity requires exact-sized regular nonsymlink file".into());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // A replacement FIFO must never turn a reviewed bounded hash into
        // an uninterruptible blocking open; don't follow a replaced link.
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Open the reparse object itself, then reject by handle metadata.
        options.custom_flags(0x00200000);
    }
    let mut f = options.open(path).map_err(|e| e.to_string())?;
    let opened = f.metadata().map_err(|e| e.to_string())?;
    if !stamp_matches(&before, &opened)? {
        return Err("pinned original identity changed while opening".into());
    }
    crate::resource_limits::reserve(BLOCK)?;
    let mut buf = vec![0u8; BLOCK];
    let mut left = bytes;
    let mut sha = crate::deps::Sha256::new();
    loop {
        crate::guard::check();
        // Read at most the admitted extent plus one byte to catch growth.
        let want = (left + 1).min(BLOCK as u64) as usize;
        let n = f.read(&mut buf[..want]).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        left = left
            .checked_sub(n as u64)
            .ok_or("pinned original identity grew during bounded read")?;
        sha.update(&buf[..n]);
        if let Some(w) = dest.as_deref_mut() {
            w.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        }
    }
    let after = f.metadata().map_err(|e| e.to_string())?;
    let live = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if left != 0
        || !stamp_matches(&opened, &after)?
        || !stamp_matches(&opened, &live)?
        || sha.finish_hex() != expected
    {
        return Err(
            "pinned original identity mismatch: reviewed full SHA-256 or exact byte extent changed"
                .into(),
        );
    }
    Ok(())
}

impl Original {
    fn admit(p: &Project, id: &str) -> Result<Self, String> {
        let a = p
            .assets
            .get(id)
            .ok_or("verified merge original asset missing")?;
        let pin = p.editorial.pinned_media.get(id).ok_or_else(|| {
            format!("verified editorial merge requires reviewed full original pin for '{id}'")
        })?;
        let extension = crate::media_pins::extension(&a.path)?;
        let resolved = crate::deps::resolve_path(p.base_dir.as_deref(), &a.path);
        if resolved.how == crate::deps::How::WindowsStyle || pin.extension != extension {
            return Err(
                "verified merge requires the native pinned single-file media interpretation".into(),
            );
        }
        if !regular(&fs::symlink_metadata(&resolved.path).map_err(|e| e.to_string())?) {
            return Err("pinned original identity requires regular nonsymlink file".into());
        }
        let canonical = resolved.path.canonicalize().map_err(|e| e.to_string())?;
        if crate::media_pins::extension(canonical.to_str().ok_or("non-UTF8 original")?)?
            != extension
        {
            return Err("pinned original canonical media interpretation changed".into());
        }
        Ok(Self {
            id: id.into(),
            authored: resolved.path,
            canonical,
            extension,
            sha: pin.sha256.clone(),
            bytes: pin.bytes,
        })
    }
    fn check_path(&self) -> Result<(), String> {
        if !regular(&fs::symlink_metadata(&self.authored).map_err(|e| e.to_string())?)
            || self.authored.canonicalize().map_err(|e| e.to_string())? != self.canonical
        {
            return Err("pinned original identity or authored canonical pathname changed".into());
        }
        Ok(())
    }
    fn copy(&self, dest: Option<&mut File>) -> Result<(), String> {
        self.check_path()?;
        hash_copy(&self.authored, self.bytes, &self.sha, dest)
            .map_err(|e| format!("pinned original '{}': {e}", self.id))?;
        self.check_path()
    }
}

struct Stage {
    root: PathBuf,
    member: PathBuf,
}
impl Drop for Stage {
    fn drop(&mut self) {
        // Read-only member must be made removable on Windows. Never change
        // permissions on a link/reparse object or original authoring file.
        #[cfg(windows)]
        if let Ok(m) = fs::symlink_metadata(&self.member) {
            if regular(&m) {
                let mut permissions = m.permissions();
                permissions.set_readonly(false);
                let _ = fs::set_permissions(&self.member, permissions);
            }
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}
impl Stage {
    fn snapshot(original: &Original) -> Result<Self, String> {
        static N: AtomicU64 = AtomicU64::new(1);
        let root = loop {
            crate::guard::check();
            let n = N
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
                .map_err(|_| "verified merge snapshot ID exhausted")?;
            let path = std::env::temp_dir()
                .join(format!("kimo-editorial-proof-{}-{n}", std::process::id()));
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&path) {
                Ok(()) => break path,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.to_string()),
            }
        };
        let member = root.join(format!("source.{}", original.extension));
        let stage = Self { root, member };
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut out = options.open(&stage.member).map_err(|e| e.to_string())?;
        original.copy(Some(&mut out))?;
        out.flush().map_err(|e| e.to_string())?;
        let mut permissions = out.metadata().map_err(|e| e.to_string())?.permissions();
        permissions.set_readonly(true);
        out.set_permissions(permissions)
            .map_err(|e| e.to_string())?;
        drop(out);
        stage.verify(original)?;
        Ok(stage)
    }
    fn verify(&self, original: &Original) -> Result<(), String> {
        hash_copy(&self.member, original.bytes, &original.sha, None)
            .map_err(|e| format!("private picture/PCM proof snapshot changed: {e}"))
    }
}

pub(in crate::av_link) struct BoundOriginals {
    originals: Vec<Original>,
    pub(in crate::av_link) total_bytes: u64,
}

impl BoundOriginals {
    pub(in crate::av_link) fn capture(
        p: &Project,
        ids: &BTreeSet<String>,
        ext: &BTreeMap<source_patch::ProofKey, i64>,
        k: Clock,
    ) -> Result<Self, String> {
        // Charge every referenced pin before any source read or private disk
        // allocation. One source may have both picture and sound roles, but
        // shares a single byte-identical proof snapshot. At most one private
        // source exists at once; the complete reviewed set is capped at 4GiB.
        let mut total_bytes = 0u64;
        for id in ids {
            let bytes = p
                .editorial
                .pinned_media
                .get(id)
                .ok_or_else(|| {
                    format!(
                        "verified editorial merge requires reviewed full original pin for '{id}'"
                    )
                })?
                .bytes;
            total_bytes = total_bytes.checked_add(bytes)
                .filter(|n| *n <= MAX_TOTAL_ORIGINAL_BYTES && bytes > 0)
                .ok_or("verified editorial merge exceeds 4GiB total pinned original bytes; divide into reel projects")?;
        }
        for (id, _) in ext.keys() {
            if !ids.contains(id) {
                return Err("native proof role has no reviewed original asset".into());
            }
        }
        let mut originals = Vec::with_capacity(ids.len());
        for id in ids {
            crate::guard::check();
            let original = Original::admit(p, id)?;
            let picture = ext.get(&(id.clone(), true));
            let sound = ext.get(&(id.clone(), false));
            if picture.is_some() || sound.is_some() {
                let stage = Stage::snapshot(&original)?;
                let asset = &p.assets[id];
                if let Some(end) = picture {
                    if source_patch::native::strict_picture(
                        &stage.member,
                        k,
                        asset.width,
                        asset.height,
                    )? < *end
                    {
                        return Err(format!(
                            "native source picture '{id}' cannot cover requested exclusive frame {end}"
                        ));
                    }
                }
                if let Some(end) = sound {
                    crate::editorial::ltc::verify_patch_pcm_strict(&stage.member, *end)?;
                }
                // Verify the exact private file after all extent probes.
                stage.verify(&original)?;
            } else {
                original.copy(None)?;
            }
            originals.push(original);
        }
        Ok(Self {
            originals,
            total_bytes,
        })
    }
    pub(in crate::av_link) fn verify_live(&self, p: &Project) -> Result<(), String> {
        for original in &self.originals {
            let current = Original::admit(p, &original.id)?;
            if original.authored != current.authored
                || original.canonical != current.canonical
                || original.bytes != current.bytes
                || original.sha != current.sha
            {
                return Err(
                    "reviewed original authored path or pinned content identity changed".into(),
                );
            }
            original.copy(None)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn owned_snapshot_consumes_pinned_bytes_across_same_stat_original_swap() {
        let root =
            std::env::temp_dir().join(format!("kimo-editorial-proof-test-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let clean = Stage {
            root: root.clone(),
            member: root.join("input.wav"),
        };
        let a = b"reviewed source bytes";
        let b = b"decoy___ source bytes";
        assert_eq!(a.len(), b.len());
        fs::write(&clean.member, a).unwrap();
        let original = Original {
            id: "recording".into(),
            authored: clean.member.clone(),
            canonical: clean.member.canonicalize().unwrap(),
            extension: "wav".into(),
            sha: crate::deps::sha256_hex(a),
            bytes: a.len() as u64,
        };
        let mtime = fs::metadata(&clean.member).unwrap().modified().unwrap();
        let write = |v: &[u8]| {
            fs::write(&clean.member, v).unwrap();
            OpenOptions::new()
                .write(true)
                .open(&clean.member)
                .unwrap()
                .set_times(fs::FileTimes::new().set_modified(mtime))
                .unwrap();
        };
        let snapshot = Stage::snapshot(&original).unwrap();
        write(b);
        assert_eq!(fs::read(&snapshot.member).unwrap(), a);
        snapshot.verify(&original).unwrap();
        assert!(
            original
                .copy(None)
                .unwrap_err()
                .contains("identity mismatch")
        );
        write(a);
        original.copy(None).unwrap();
        assert_eq!(fs::read(&snapshot.member).unwrap(), a);
    }
}
