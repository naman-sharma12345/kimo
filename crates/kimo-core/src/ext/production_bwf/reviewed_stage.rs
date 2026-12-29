//! Final publication guard for the reviewed binaural and elastic delivery
//! routes only. Keep the actual stage directory open, verify every exact
//! regular member after live inputs, and never clean a replaced directory.
use super::*;
use crate::ext::verified_project_package as publish;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NativeId(u64, [u8; 16]);
#[cfg(unix)]
fn native_id(file: &File) -> Result<NativeId, String> {
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata().map_err(io)?;
    if m.ino() == 0 {
        return Err("reviewed sound stage requires actual native inode identity".into());
    }
    let mut id = [0; 16];
    id[..8].copy_from_slice(&m.ino().to_le_bytes());
    Ok(NativeId(m.dev(), id))
}
#[cfg(windows)]
fn native_id(file: &File) -> Result<NativeId, String> {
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
            out: *mut c_void,
            size: u32,
        ) -> i32;
    }
    let mut id = MaybeUninit::<FileIdInfo>::uninit();
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            18,
            id.as_mut_ptr().cast(),
            std::mem::size_of::<FileIdInfo>() as u32,
        )
    } == 0
    {
        return Err("reviewed sound stage requires actual Windows 128-bit file identity".into());
    }
    let id = unsafe { id.assume_init() };
    if id.id == [0; 16] {
        return Err("reviewed sound stage Windows native file identity unavailable".into());
    }
    Ok(NativeId(id.volume, id.id))
}
#[cfg(not(any(unix, windows)))]
fn native_id(_: &File) -> Result<NativeId, String> {
    Err("reviewed sound stage native directory/file identity unsupported on this platform".into())
}
/// Unlike user-restorable mtime, the native inode/file change clock catches
/// an earlier checked member rewritten during a later member's full hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ChangeStamp(i64, i64);
#[cfg(unix)]
fn change_stamp(file: &File) -> Result<ChangeStamp, String> {
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata().map_err(io)?;
    Ok(ChangeStamp(m.ctime(), m.ctime_nsec()))
}
#[cfg(windows)]
fn change_stamp(file: &File) -> Result<ChangeStamp, String> {
    use std::{ffi::c_void, mem::MaybeUninit, os::windows::io::AsRawHandle};
    #[repr(C)]
    struct FileBasicInfo {
        creation: i64,
        access: i64,
        write: i64,
        change: i64,
        attributes: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandleEx(
            h: *mut c_void,
            class: i32,
            out: *mut c_void,
            size: u32,
        ) -> i32;
    }
    let mut basic = MaybeUninit::<FileBasicInfo>::uninit();
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            0,
            basic.as_mut_ptr().cast(),
            std::mem::size_of::<FileBasicInfo>() as u32,
        )
    } == 0
    {
        return Err("reviewed sound stage requires actual Windows native file change clock".into());
    }
    let basic = unsafe { basic.assume_init() };
    if basic.change <= 0 {
        return Err("reviewed sound stage Windows native file change clock unavailable".into());
    }
    Ok(ChangeStamp(basic.change, 0))
}
#[cfg(not(any(unix, windows)))]
fn change_stamp(_: &File) -> Result<ChangeStamp, String> {
    Err("reviewed sound stage native file change clock unsupported".into())
}
fn real_directory(m: &fs::Metadata) -> Result<(), String> {
    if !m.is_dir() || m.file_type().is_symlink() {
        return Err("reviewed sound stage path is not an actual regular directory".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err("reviewed sound stage directory is a reparse point".into());
        }
    }
    Ok(())
}
fn directory(path: &Path) -> Result<File, String> {
    real_directory(&fs::symlink_metadata(path).map_err(io)?)?;
    let mut o = OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // BACKUP_SEMANTICS + OPEN_REPARSE_POINT; default sharing includes delete.
        o.custom_flags(0x02000000 | 0x00200000);
    }
    let f = o.open(path).map_err(io)?;
    real_directory(&f.metadata().map_err(io)?)?;
    Ok(f)
}
struct DirectoryPin {
    file: File,
    id: NativeId,
}
impl DirectoryPin {
    fn new(path: &Path) -> Result<Self, String> {
        let file = directory(path)?;
        let id = native_id(&file)?;
        Ok(Self { file, id })
    }
    fn check(&self, path: &Path) -> Result<(), String> {
        if native_id(&self.file)? != self.id || native_id(&directory(path)?)? != self.id {
            return Err("reviewed sound stage directory identity was replaced".into());
        }
        Ok(())
    }
}
pub(super) struct ReviewedStage(pub(super) PathBuf, bool, DirectoryPin, DirectoryPin);
impl ReviewedStage {
    pub(super) fn new(parent: &Path) -> Result<Self, String> {
        let p = DirectoryPin::new(parent)?;
        for _ in 0..64 {
            let path = parent.join(format!(
                ".kimo-recorder-channels-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let mut b = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                b.mode(0o700);
            }
            match b.create(&path) {
                Ok(()) => {
                    let d = DirectoryPin::new(&path)?;
                    let stage = Self(path, false, d, p);
                    stage.check()?;
                    return Ok(stage);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(io(e)),
            }
        }
        Err("unable to reserve private reviewed sound stage".into())
    }
    fn check(&self) -> Result<(), String> {
        self.3.check(
            self.0
                .parent()
                .ok_or("reviewed sound stage parent missing")?,
        )?;
        self.2.check(&self.0)
    }
    fn members(&self, expected: &BTreeSet<String>) -> Result<(), String> {
        self.check()?;
        let mut actual = BTreeSet::new();
        for ent in fs::read_dir(&self.0).map_err(io)? {
            let ent = ent.map_err(io)?;
            let name = ent
                .file_name()
                .into_string()
                .map_err(|_| "reviewed sound stage contains unexpected member")?;
            if !expected.contains(&name) || !actual.insert(name) {
                return Err("reviewed sound stage contains unexpected member".into());
            }
            stamp(&fs::symlink_metadata(ent.path()).map_err(io)?)?;
        }
        if &actual != expected {
            return Err("reviewed sound stage exact output member inventory differs".into());
        }
        self.check()
    }
    /// Must run only after every original and private input was reverified
    /// and removed. Bind the complete final package rather than only the
    /// earlier output names; a foreign stage replacement is never published.
    pub(super) fn finish(
        &mut self,
        dest: &Path,
        outputs: &[Value],
        manifest_sha: &str,
        manifest_bytes: u64,
    ) -> Result<(), String> {
        let mut expected = BTreeSet::new();
        let mut members = vec![];
        for o in outputs {
            let n = o["file"]
                .as_str()
                .ok_or("reviewed sound output name missing")?;
            if n.is_empty()
                || n.len() > 128
                || !n
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
                || n == "."
                || n == ".."
                || !expected.insert(n.to_owned())
            {
                return Err("reviewed sound stage invalid output member name".into());
            }
            members.push((
                n,
                o["file_sha256"]
                    .as_str()
                    .ok_or("reviewed sound output digest missing")?,
                o["file_bytes"]
                    .as_u64()
                    .ok_or("reviewed sound output size missing")?,
            ));
        }
        if !expected.insert("manifest.json".into()) {
            return Err("reviewed sound stage output aliases manifest".into());
        }
        members.push(("manifest.json", manifest_sha, manifest_bytes));
        self.members(&expected)?;
        publish::sync_dir(&self.0)?;
        let directory_change = change_stamp(&self.2.file)?;
        let mut retained = vec![];
        let mut buffer = vec![0; BLOCK];
        for (name, want, size) in members {
            self.check()?;
            let path = self.0.join(name);
            let (mut file, st) = guarded_input(&path)?;
            let id = native_id(&file)?;
            let change = change_stamp(&file)?;
            if st.0 != size {
                return Err("reviewed sound stage final output size changed".into());
            }
            let mut sha = Sha256::new();
            let mut left = size;
            while left > 0 {
                crate::guard::check();
                let n = left.min(BLOCK as u64) as usize;
                file.read_exact(&mut buffer[..n]).map_err(io)?;
                sha.update(&buffer[..n]);
                left -= n as u64;
            }
            if file.read(&mut [0; 1]).map_err(io)? != 0
                || sha.finish_hex() != want
                || !unchanged(&file, &path, st)?
                || change_stamp(&file)? != change
            {
                return Err(
                    "reviewed sound stage final output full SHA256 or native size changed".into(),
                );
            }
            retained.push((file, path, id, st, change));
        }
        self.members(&expected)?;
        for (file, path, id, st, change) in &retained {
            let (now, st2) = guarded_input(path)?;
            if *st != st2
                || native_id(file)? != *id
                || native_id(&now)? != *id
                || !unchanged(file, path, *st)?
                || change_stamp(file)? != *change
                || change_stamp(&now)? != *change
            {
                return Err("reviewed sound stage final output native identity changed".into());
            }
        }
        self.check()?;
        if change_stamp(&self.2.file)? != directory_change {
            return Err(
                "reviewed sound stage final output inventory changed during hash verification"
                    .into(),
            );
        }
        crate::guard::check();
        publish::publish(&self.0, dest)?;
        self.1 = true;
        Ok(())
    }
}
impl Drop for ReviewedStage {
    fn drop(&mut self) {
        if !self.1 && self.check().is_ok() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn same_stat_rewrite_of_already_hashed_member_changes_native_clock() {
        let st = ReviewedStage::new(&std::env::temp_dir()).unwrap();
        let p = st.0.join("checked.wav");
        fs::write(&p, [1u8; 32]).unwrap();
        let (file, stamp) = guarded_input(&p).unwrap();
        let id = native_id(&file).unwrap();
        let change = change_stamp(&file).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        {
            let mut live = OpenOptions::new().write(true).open(&p).unwrap();
            live.write_all(&[2u8; 32]).unwrap();
            live.set_times(std::fs::FileTimes::new().set_modified(stamp.1))
                .unwrap();
            live.sync_all().unwrap();
        }
        let (new, stamp2) = guarded_input(&p).unwrap();
        assert_eq!(stamp, stamp2);
        assert_eq!(id, native_id(&new).unwrap());
        assert_ne!(change, change_stamp(&file).unwrap());
        assert_ne!(change, change_stamp(&new).unwrap());
    }
}
