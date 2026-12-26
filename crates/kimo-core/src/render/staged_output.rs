//! Replacing an existing deliverable is transactional. Encoding and mixing may
//! finish at different times; neither a failed late audio pass nor cancellation
//! should replace yesterday's master with today's video-only intermediate.
use std::{
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

struct Stage {
    dir: PathBuf,
    retain: bool,
}
impl Drop for Stage {
    fn drop(&mut self) {
        if !self.retain {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

pub(crate) fn publish_completed<T>(
    path: &str,
    render: impl FnOnce(&str) -> Result<T, String>,
) -> Result<T, String> {
    publish(path, true, render)
}

/// Atomic create-if-absent: another exporter may win while this one renders.
pub(crate) fn publish_new<T>(
    path: &str,
    render: impl FnOnce(&str) -> Result<T, String>,
) -> Result<T, String> {
    publish(path, false, render)
}
fn publish<T>(
    path: &str,
    overwrite: bool,
    render: impl FnOnce(&str) -> Result<T, String>,
) -> Result<T, String> {
    let target = Path::new(path);
    let previous = match std::fs::symlink_metadata(target) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("inspect render destination: {e}")),
        Ok(_) if !overwrite => return Err("output exists; refusing to replace it".into()),
        Ok(meta) if !meta.file_type().is_file() => {
            return Err("cannot replace a non-regular render destination".into())
        }
        Ok(meta) => Some(meta),
    };
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = target
        .file_name()
        .ok_or("render destination missing filename")?;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut stage = (0..64)
        .find_map(|_| {
            let dir = parent.join(format!(
                ".kimo-render-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let mut builder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&dir) {
                Ok(()) => Some(Ok(Stage { dir, retain: false })),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => None,
                Err(e) => Some(Err(format!("stage render destination: {e}"))),
            }
        })
        .ok_or("unable to allocate render staging directory")??;
    let output = stage.dir.join(name);
    let result = match render(output.to_str().ok_or("invalid render staging path")?) {
        Ok(v) => v,
        Err(e)
            if e.contains("recoverable video at ")
                || (e.contains("video-only output restored") && output.is_file()) =>
        {
            // The inner mux transaction has deliberately preserved a completed
            // picture encode. Keep its actual location, not a broken master at
            // the final requested path. Earlier render failures are discarded.
            stage.retain = true;
            return Err(format!(
                "{e}; final output was not replaced; recovery directory: {}",
                stage.dir.display()
            ));
        }
        Err(e) => return Err(e),
    };
    crate::guard::check();
    #[cfg(unix)]
    if let Some(previous) = previous {
        use std::os::unix::fs::PermissionsExt;
        // Never make a restrictive old master world-readable during replacement.
        // Do not propagate set-id or sticky permission bits to a new media file.
        std::fs::set_permissions(
            &output,
            std::fs::Permissions::from_mode(previous.permissions().mode() & 0o777),
        )
        .map_err(|e| format!("retain render permissions: {e}"))?;
    }
    #[cfg(not(unix))]
    let _ = previous;
    if overwrite {
        std::fs::rename(output, target).map_err(|e| format!("replace completed render: {e}"))?;
    } else {
        // Stage and destination are on the same volume. Hard linking both
        // publishes the finished file and refuses collisions in one operation.
        // Unsupported filesystems fail closed rather than expose partial bytes.
        std::fs::hard_link(output, target)
            .map_err(|e| format!("publish new render without replacing an existing file: {e}"))?;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_clobber_if_another_writer_wins_while_rendering() {
        let dir = std::env::temp_dir().join(format!("kimo-no-clobber-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dst = dir.join("master.wav");
        let r = publish_new(dst.to_str().unwrap(), |draft| {
            std::fs::write(draft, b"our completed render").unwrap();
            std::fs::write(&dst, b"other writer").unwrap();
            Ok(())
        });
        assert!(r.is_err());
        assert_eq!(std::fs::read(&dst).unwrap(), b"other writer");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn replacing_a_private_master_does_not_widen_mode_or_expose_staging() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("kimo-stage-mode-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dst = dir.join("restricted.mp4");
        std::fs::write(&dst, b"old").unwrap();
        std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o600)).unwrap();
        publish_completed(dst.to_str().unwrap(), |draft| {
            assert_eq!(
                std::fs::metadata(Path::new(draft).parent().unwrap())
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o077,
                0
            );
            std::fs::write(draft, b"new").map_err(|e| e.to_string())
        })
        .unwrap();
        assert_eq!(
            std::fs::metadata(&dst).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(std::fs::read(&dst).unwrap(), b"new");
        std::fs::remove_file(dst).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn failed_or_cancelled_late_mix_preserves_original_and_cleans_stage() {
        let dir = std::env::temp_dir().join(format!("kimo-late-mix-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("feature.mp4");
        std::fs::write(&file, b"old master").unwrap();
        let p = file.to_str().unwrap();
        let failed = publish_completed(p, |draft| {
            std::fs::write(draft, b"intermediate").unwrap();
            Err::<(), _>("failed audio mix".into())
        });
        assert!(failed.is_err());
        assert_eq!(std::fs::read(p).unwrap(), b"old master");
        let token = crate::guard::new_token();
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            crate::guard::with_token(&token, || {
                publish_completed(p, |draft| {
                    std::fs::write(draft, b"intermediate").unwrap();
                    token.store(true, Ordering::Relaxed);
                    Ok(())
                })
            })
        }));
        assert!(panicked.is_err());
        assert_eq!(std::fs::read(p).unwrap(), b"old master");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        publish_completed(p, |draft| {
            std::fs::write(draft, b"new master").map_err(|e| e.to_string())
        })
        .unwrap();
        assert_eq!(std::fs::read(p).unwrap(), b"new master");
        let fresh = dir.join("fresh.mp4");
        let err = publish_completed(fresh.to_str().unwrap(), |draft| {
            std::fs::write(draft, b"unfinished").unwrap();
            Err::<(), _>("budget error".into())
        });
        assert!(err.is_err());
        assert!(!fresh.exists());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let token = crate::guard::new_token();
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            crate::guard::with_token(&token, || {
                publish_completed(fresh.to_str().unwrap(), |draft| {
                    std::fs::write(draft, b"partial").unwrap();
                    token.store(true, Ordering::Relaxed);
                    Ok(())
                })
            })
        }))
        .is_err());
        assert!(!fresh.exists());
        let recovered = publish_completed(fresh.to_str().unwrap(), |draft| {
            std::fs::write(draft, b"encoded video only").unwrap();
            Err::<(), _>("audio mux failed; completed video-only output restored".into())
        })
        .unwrap_err();
        assert!(!fresh.exists());
        let recovered_dir = Path::new(recovered.split("recovery directory: ").last().unwrap());
        assert_eq!(
            std::fs::read(recovered_dir.join("fresh.mp4")).unwrap(),
            b"encoded video only"
        );
        std::fs::remove_dir_all(recovered_dir).unwrap();
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
