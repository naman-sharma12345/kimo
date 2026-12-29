//! Tool-local physical source identity. Distinct canonical paths alone
//! do not distinguish hardlinks to a single actual native source file.
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Identity {
    device: u64,
    file: [u8; 16],
}
#[cfg(unix)]
fn id64(device: u64, file: u64) -> Identity {
    let mut bytes = [0; 16];
    bytes[..8].copy_from_slice(&file.to_le_bytes());
    Identity {
        device,
        file: bytes,
    }
}
#[cfg(unix)]
fn native_id(m: &fs::Metadata) -> Result<Identity, String> {
    use std::os::unix::fs::MetadataExt;
    if !m.is_file() || m.file_type().is_symlink() || m.ino() == 0 {
        return Err(
            "stereo physical source requires an identifiable regular nonsymlink file".into(),
        );
    }
    Ok(id64(m.dev(), m.ino()))
}
#[cfg(unix)]
fn handle_identity(file: &fs::File) -> Result<Identity, String> {
    native_id(&file.metadata().map_err(|e| e.to_string())?)
}
#[cfg(unix)]
fn identity(path: &Path) -> Result<(Identity, fs::File), String> {
    use std::os::unix::fs::OpenOptionsExt;
    let before = native_id(&fs::symlink_metadata(path).map_err(|e| e.to_string())?)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|e| e.to_string())?;
    if handle_identity(&file)? != before
        || native_id(&fs::symlink_metadata(path).map_err(|e| e.to_string())?)? != before
    {
        return Err("stereo physical original file changed while opening".into());
    }
    Ok((before, file))
}
#[cfg(windows)]
fn regular_windows(m: &fs::Metadata) -> Result<(), String> {
    use std::os::windows::fs::MetadataExt;
    if !m.is_file() || m.file_type().is_symlink() || m.file_attributes() & 0x400 != 0 {
        return Err(
            "stereo physical source requires an identifiable regular nonreparse file".into(),
        );
    }
    Ok(())
}
#[cfg(windows)]
fn handle_identity(file: &fs::File) -> Result<Identity, String> {
    use std::{ffi::c_void, mem::MaybeUninit, os::windows::io::AsRawHandle};
    #[repr(C)]
    struct FileIdInfo {
        volume: u64,
        id: [u8; 16],
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandleEx(
            h: *mut c_void,
            class: i32,
            target: *mut c_void,
            size: u32,
        ) -> i32;
    }
    regular_windows(&file.metadata().map_err(|e| e.to_string())?)?;
    let mut id = MaybeUninit::<FileIdInfo>::uninit();
    // SAFETY: valid owned file handle and correctly sized C buffer;
    // Windows initializes FILE_ID_INFO on a nonzero success result.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            18,
            id.as_mut_ptr().cast(),
            std::mem::size_of::<FileIdInfo>() as u32,
        )
    };
    if ok == 0 {
        return Err("stereo strict physical original requires native Windows 128-bit FILE_ID_INFO; no legacy file-index fallback".into());
    }
    let id = unsafe { id.assume_init() };
    if id.id == [0; 16] {
        return Err("stereo physical original native Windows file ID unavailable".into());
    }
    Ok(Identity {
        device: id.volume,
        file: id.id,
    })
}
#[cfg(windows)]
fn identity(path: &Path) -> Result<(Identity, fs::File), String> {
    use std::os::windows::fs::OpenOptionsExt;
    fn get(path: &Path) -> Result<(Identity, fs::File), String> {
        regular_windows(&fs::symlink_metadata(path).map_err(|e| e.to_string())?)?;
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(0x00200000)
            .open(path)
            .map_err(|e| e.to_string())?;
        Ok((handle_identity(&file)?, file))
    }
    let (id, handle) = get(path)?;
    if get(path)?.0 != id {
        return Err("stereo physical original file changed while opening".into());
    }
    Ok((id, handle))
}
#[cfg(not(any(unix, windows)))]
fn handle_identity(_: &fs::File) -> Result<Identity, String> {
    Err("stereo physical original identity requires Linux/Windows native file ID support".into())
}
#[cfg(not(any(unix, windows)))]
fn identity(_: &Path) -> Result<(Identity, fs::File), String> {
    Err("stereo physical original identity requires Linux/Windows native file ID support".into())
}
pub(in crate::ext::verified_exr_sequence) struct Pin {
    path: PathBuf,
    id: Identity,
    // Keep the actual reviewed physical handle alive until transaction
    // completion; prevents native identity reuse, including Windows
    // file-index lifetime constraints. At most 4*(120+1) handles.
    _handle: fs::File,
}
pub(in crate::ext::verified_exr_sequence) struct Registry {
    seen: BTreeSet<Identity>,
}
impl Registry {
    pub(in crate::ext::verified_exr_sequence) fn new() -> Self {
        Self {
            seen: BTreeSet::new(),
        }
    }
    pub(in crate::ext::verified_exr_sequence) fn pin(&mut self, path: PathBuf) -> Result<Pin, String> {
        let (id, handle) = identity(&path)?;
        if !self.seen.insert(id) {
            return Err("stereo independently reviewed originals require distinct physical source files; hardlink alias refused".into());
        }
        Ok(Pin {
            path,
            id,
            _handle: handle,
        })
    }
}
impl Pin {
    pub(in crate::ext::verified_exr_sequence) fn check_handle(&self, handle: &fs::File) -> Result<(), String> {
        if handle_identity(handle)? != self.id {
            return Err("stereo actual consumed original handle differs from reviewed physical file identity".into());
        }
        Ok(())
    }
    pub(in crate::ext::verified_exr_sequence) fn check(&self) -> Result<(), String> {
        if identity(&self.path)?.0 != self.id {
            return Err("stereo reviewed physical original file identity changed".into());
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[cfg(any(unix, windows))]
    fn actual_hardlink_alias_refuses_but_equal_distinct_physical_files_pass() {
        let p =
            std::env::temp_dir().join(format!("kimo-stereo-physical-test-{}", std::process::id()));
        fs::create_dir(&p).unwrap();
        struct Clean(PathBuf);
        impl Drop for Clean {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Clean(p.clone());
        fs::write(p.join("a"), b"equal reviewed bytes").unwrap();
        fs::write(p.join("b"), b"equal reviewed bytes").unwrap();
        let mut reg = Registry::new();
        let a = reg.pin(p.join("a")).unwrap();
        let _b = reg.pin(p.join("b")).unwrap();
        // Actual consumed file handle validation rejects an equal-byte
        // different physical source, not merely a changed path stamp.
        assert!(
            a.check_handle(&fs::File::open(p.join("a")).unwrap())
                .is_ok()
        );
        assert!(
            a.check_handle(&fs::File::open(p.join("b")).unwrap())
                .unwrap_err()
                .contains("actual consumed original handle")
        );
        fs::hard_link(p.join("a"), p.join("c")).unwrap();
        assert!(reg.pin(p.join("c")).is_err());
        fs::remove_file(p.join("a")).unwrap();
        fs::hard_link(p.join("b"), p.join("a")).unwrap();
        assert!(a.check().is_err());
    }
}
