//! Route-local verified final Avid Atom package publication. Use the same
//! native held-identity/change-clock strategy as reviewed sound delivery,
//! without changing existing OP1a or other legacy publication behavior.
use super::*;
#[derive(Clone,Copy,PartialEq,Eq)]
struct NativeId(u64,[u8;16]);
#[cfg(unix)]
fn native(file:&File)->Result<NativeId,String>{
    use std::os::unix::fs::MetadataExt;
    let m=file.metadata().map_err(io)?;if m.ino()==0{return Err("Avid publication native inode identity unavailable".into())}
    let mut id=[0;16];id[..8].copy_from_slice(&m.ino().to_le_bytes());Ok(NativeId(m.dev(),id))
}
#[cfg(windows)]
fn native(file:&File)->Result<NativeId,String>{
    use std::{ffi::c_void,mem::MaybeUninit,os::windows::io::AsRawHandle};
    #[repr(C)]struct FileIdInfo{volume:u64,id:[u8;16]}
    #[link(name="kernel32")]unsafe extern "system"{fn GetFileInformationByHandleEx(h:*mut c_void,class:i32,out:*mut c_void,size:u32)->i32;}
    let mut id=MaybeUninit::<FileIdInfo>::uninit();
    if unsafe{GetFileInformationByHandleEx(file.as_raw_handle(),18,id.as_mut_ptr().cast(),std::mem::size_of::<FileIdInfo>() as u32)}==0{
        return Err("Avid publication requires actual Windows 128-bit native identity".into())
    }
    let id=unsafe{id.assume_init()};if id.id==[0;16]{return Err("Avid publication Windows native identity unavailable".into())}Ok(NativeId(id.volume,id.id))
}
#[cfg(not(any(unix,windows)))]
fn native(_: &File)->Result<NativeId,String>{Err("Avid publication native file identity unsupported".into())}
#[derive(Clone,Copy,PartialEq,Eq)]
struct Change(i64,i64);
#[cfg(unix)]
fn change(file:&File)->Result<Change,String>{use std::os::unix::fs::MetadataExt;let m=file.metadata().map_err(io)?;Ok(Change(m.ctime(),m.ctime_nsec()))}
#[cfg(windows)]
fn change(file:&File)->Result<Change,String>{
    use std::{ffi::c_void,mem::MaybeUninit,os::windows::io::AsRawHandle};
    #[repr(C)]struct FileBasicInfo{creation:i64,access:i64,write:i64,change:i64,attributes:u32}
    #[link(name="kernel32")]unsafe extern "system"{fn GetFileInformationByHandleEx(h:*mut c_void,class:i32,out:*mut c_void,size:u32)->i32;}
    let mut v=MaybeUninit::<FileBasicInfo>::uninit();
    if unsafe{GetFileInformationByHandleEx(file.as_raw_handle(),0,v.as_mut_ptr().cast(),std::mem::size_of::<FileBasicInfo>() as u32)}==0{return Err("Avid publication requires Windows native file change clock".into())}
    let v=unsafe{v.assume_init()};if v.change<=0{return Err("Avid publication Windows file change clock unavailable".into())}Ok(Change(v.change,0))
}
#[cfg(not(any(unix,windows)))]
fn change(_: &File)->Result<Change,String>{Err("Avid publication native file change clock unsupported".into())}
fn dirmeta(m:&fs::Metadata)->Result<(),String>{
    if !m.is_dir()||m.file_type().is_symlink(){return Err("Avid publication requires real nonsymlink directory".into())}
    #[cfg(windows)]{use std::os::windows::fs::MetadataExt;if m.file_attributes()&0x400!=0{return Err("Avid publication directory reparse point".into())}}
    Ok(())
}
fn directory(path:&Path)->Result<File,String>{
    dirmeta(&fs::symlink_metadata(path).map_err(io)?)?;
    let mut o=OpenOptions::new();o.read(true);
    #[cfg(unix)]{use std::os::unix::fs::OpenOptionsExt;o.custom_flags(libc::O_NOFOLLOW|libc::O_DIRECTORY|libc::O_NONBLOCK);}
    #[cfg(windows)]{use std::os::windows::fs::OpenOptionsExt;o.custom_flags(0x02000000|0x00200000);}
    let f=o.open(path).map_err(io)?;dirmeta(&f.metadata().map_err(io)?)?;Ok(f)
}
pub(super) struct DirPin{file:File,id:NativeId}
impl DirPin{
    pub(super) fn new(path:&Path)->Result<Self,String>{let file=directory(path)?;let id=native(&file)?;Ok(Self{file,id})}
    pub(super) fn check(&self,path:&Path)->Result<(),String>{
        if native(&self.file)?!=self.id||native(&directory(path)?)?!=self.id{return Err("Avid publication native directory identity changed".into())}Ok(())
    }
}
pub(super) struct Stage{pub(super) path:PathBuf,published:bool,parent:DirPin,dir:DirPin}
impl Stage{
    pub(super) fn new(dest:&Path)->Result<Self,String>{
        static NEXT:AtomicU64=AtomicU64::new(0);
        let parent=dest.parent().ok_or("Avid publication missing destination parent")?;
        if regular_dir(parent)?!=parent{return Err("Avid publication requires canonical real parent".into())}
        match fs::symlink_metadata(dest){Ok(_)=>return Err("Avid output destination already exists".into()),Err(e) if e.kind()==std::io::ErrorKind::NotFound=>{},Err(e)=>return Err(io(e))}
        let parent_pin=DirPin::new(parent)?;
        for _ in 0..64{
            let path=parent.join(format!(".kimo-op1a-avid-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
            let mut b=fs::DirBuilder::new();
            #[cfg(unix)]{use std::os::unix::fs::DirBuilderExt;b.mode(0o700);}
            match b.create(&path){
                Ok(())=>{let dir=DirPin::new(&path)?;let out=Self{path,published:false,parent:parent_pin,dir};out.check()?;return Ok(out)},
                Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>continue,
                Err(e)=>return Err(io(e))
            }
        }
        Err("Avid private publication stage unavailable".into())
    }
    pub(super) fn check(&self)->Result<(),String>{
        self.parent.check(self.path.parent().ok_or("Avid publication missing stage parent")?)?;self.dir.check(&self.path)
    }
    fn members(&self,names:&BTreeSet<&str>)->Result<(),String>{
        self.check()?;let mut seen=BTreeSet::new();
        for e in fs::read_dir(&self.path).map_err(io)?{
            crate::guard::check();let e=e.map_err(io)?;
            let name=e.file_name().into_string().map_err(|_|"Avid publication staged member invalid UTF8")?;
            if !names.contains(name.as_str())||!seen.insert(name){return Err("Avid publication unexpected staged member".into())}
            stamp(&fs::symlink_metadata(e.path()).map_err(io)?)?;
        }
        if seen.len()!=names.len(){return Err("Avid publication missing staged members".into())}self.check()
    }
    /// Called only after the actual live source has been rehashed and all
    /// private work removed. Keep every member handle/stamp across the
    /// entire sequence of complete hashes, then reopen and compare before
    /// publication. On Windows use native 128-bit identity and ChangeTime;
    /// Unix uses inode/dev and ctime, not merely user-restorable mtime.
    pub(super) fn finish(&mut self,dest:&Path,expected:&[(&str,&str,u64)])->Result<(),String>{
        self.finish_inner(dest,expected,|_|Ok(()))
    }
    fn finish_inner(&mut self,dest:&Path,expected:&[(&str,&str,u64)],mut after_hash:impl FnMut(usize)->Result<(),String>)->Result<(),String>{
        let names=expected.iter().map(|(n,_,_)|*n).collect::<BTreeSet<_>>();
        if names.len()!=expected.len(){return Err("Avid publication duplicate member identity".into())}
        self.members(&names)?;package::sync_dir(&self.path)?;
        let dir_change=change(&self.dir.file)?;
        let mut held=Vec::new();let mut buf=vec![0u8;65536];
        for (ordinal,(name,want,size)) in expected.iter().enumerate(){
            self.check()?;let path=self.path.join(name);
            let st=stamp(&fs::symlink_metadata(&path).map_err(io)?)?;let mut file=open_regular(&path)?;
            let id=native(&file)?;let changed=change(&file)?;
            if st.bytes!=*size||stamp(&file.metadata().map_err(io)?)?!=st{return Err("Avid publication final member size or identity changed".into())}
            let mut h=Sha256::new();let mut left=*size;
            while left!=0{crate::guard::check();let n=left.min(buf.len() as u64) as usize;file.read_exact(&mut buf[..n]).map_err(io)?;h.update(&buf[..n]);left-=n as u64;}
            if file.read(&mut[0;1]).map_err(io)?!=0||h.finish_hex()!=*want||stamp(&file.metadata().map_err(io)?)?!=st||stamp(&fs::symlink_metadata(&path).map_err(io)?)?!=st||change(&file)?!=changed{return Err("Avid publication final full output hash/native extent changed".into())}
            held.push((file,path,id,st,changed));
            after_hash(ordinal)?;
        }
        self.members(&names)?;
        for (file,path,id,st,changed) in &held{
            let now=open_regular(path)?;
            if native(file)?!=*id||native(&now)?!=*id||stamp(&file.metadata().map_err(io)?)?!=*st||stamp(&now.metadata().map_err(io)?)?!=*st||stamp(&fs::symlink_metadata(path).map_err(io)?)?!=*st||change(file)?!=*changed||change(&now)?!=*changed{
                return Err("Avid publication previously hashed output native identity/change clock differs".into())
            }
        }
        self.check()?;if change(&self.dir.file)?!=dir_change{return Err("Avid publication directory changed during complete member hashes".into())}
        crate::guard::check();package::publish(&self.path,dest)?;self.published=true;
        Ok(())
    }
}
impl Drop for Stage{
    fn drop(&mut self){if !self.published&&self.check().is_ok(){let _=fs::remove_dir_all(&self.path);}}
}

#[cfg(all(test,unix))]
mod tests {
    use super::*;
    fn parent()->PathBuf{
        static N:AtomicU64=AtomicU64::new(0);
        let root=fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("kimo-avid-native-publish-test-{}-{}",std::process::id(),N.fetch_add(1,Ordering::Relaxed)));
        fs::create_dir(&root).unwrap();root
    }
    #[test]
    fn atom_final_same_stat_rewrite_of_already_hashed_member_refuses(){
        let root=parent();let dest=root.join("delivery");let mut st=Stage::new(&dest).unwrap();
        let first=st.path.join("first.mxf");
        write_new(&first,b"reviewed frame").unwrap();
        write_new(&st.path.join("second.mxf"),b"reviewed sound").unwrap();
        write_new(&st.path.join("manifest.json"),b"receipt").unwrap();
        let a=sha256_hex(b"reviewed frame");let b=sha256_hex(b"reviewed sound");let m=sha256_hex(b"receipt");
        let expected=[("first.mxf",a.as_str(),14),("second.mxf",b.as_str(),14),("manifest.json",m.as_str(),7)];
        let original=first.metadata().unwrap();let before=original.modified().unwrap();
        let result=st.finish_inner(&dest,&expected,|i|{
            if i==0 {
                // First file's full guarded hash is finished. Mutate it
                // while the later package member hashes are still pending,
                // then restore its exact user-visible modified timestamp.
                let mut f=OpenOptions::new().write(true).open(&first).map_err(io)?;
                f.write_all(b"tampered frame").map_err(io)?;f.sync_all().map_err(io)?;
                f.set_times(std::fs::FileTimes::new().set_modified(before).set_accessed(original.accessed().map_err(io)?)).map_err(io)?;
                assert_eq!(f.metadata().map_err(io)?.modified().map_err(io)?,before);
                assert_eq!(f.metadata().map_err(io)?.len(),14);
            }Ok(())
        });
        assert!(result.unwrap_err().contains("previously hashed output native identity/change clock"));
        assert!(!dest.exists());drop(st);fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn atom_private_stage_drop_never_removes_competing_replacement(){
        let root=parent();let dest=root.join("delivery");let st=Stage::new(&dest).unwrap();
        let former=st.path.clone();let moved=root.join("former-stage");fs::rename(&former,&moved).unwrap();
        fs::create_dir(&former).unwrap();write_new(&former.join("owner"),b"competing owner").unwrap();
        assert!(st.check().is_err());drop(st);
        assert_eq!(fs::read(former.join("owner")).unwrap(),b"competing owner");
        fs::remove_dir_all(root).unwrap();
    }
}
