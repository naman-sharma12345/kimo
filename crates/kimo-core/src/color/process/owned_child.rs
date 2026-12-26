//! Own the media process tree, not just the first process handle. A helper
//! shell/wrapper can leave an inherited pipe open after its parent exits.
//! Pipe reader/writer threads can only be joined after the owner terminates.
use std::io;
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, ExitStatus};

pub(super) struct OwnedChild {
    child: Child,
    status: Option<ExitStatus>,
    #[cfg(windows)]
    job: Option<std::os::windows::io::OwnedHandle>,
}
impl OwnedChild {
    pub(super) fn spawn(cmd: &mut Command) -> io::Result<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
            Ok(Self {
                child: cmd.spawn()?,
                status: None,
            })
        }
        #[cfg(windows)]
        {
            // Attach before any user code can spawn descendants. A plain
            // post-spawn AssignProcessToJobObject has an inheritance race.
            use std::os::windows::process::CommandExt;
            let job = windows::new_job()?;
            let mut child = cmd
                .creation_flags(windows::CREATE_SUSPENDED | windows::CREATE_NO_WINDOW)
                .spawn()?;
            if let Err(e) = windows::attach_and_resume(&job, &child) {
                // Still suspended on attach failure; if resume failed after
                // assignment, closing the job also terminates the tree.
                drop(job);
                let _ = child.kill();
                let _ = child.wait();
                return Err(io::Error::other(format!(
                    "could not contain media subprocess in Windows job: {e}"
                )));
            }
            Ok(Self {
                child,
                status: None,
                job: Some(job),
            })
        }
        #[cfg(not(any(unix, windows)))]
        {
            Ok(Self {
                child: cmd.spawn()?,
                status: None,
            })
        }
    }
    pub(super) fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.child.stdout.take()
    }
    pub(super) fn take_stderr(&mut self) -> Option<ChildStderr> {
        self.child.stderr.take()
    }
    pub(super) fn take_stdin(&mut self) -> Option<ChildStdin> {
        self.child.stdin.take()
    }
    #[cfg(test)]
    pub(super) fn id(&self) -> u32 {
        self.child.id()
    }

    /// On Unix WNOWAIT observes the direct child without reaping it. Its
    /// process group leader PID cannot be reused until group termination
    /// completes, so killing the group cannot hit an unrelated later process.
    #[cfg(unix)]
    fn unix_exited(&self) -> io::Result<bool> {
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        loop {
            let r = unsafe {
                libc::waitid(
                    libc::P_PID,
                    self.child.id() as libc::id_t,
                    &mut info,
                    libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                )
            };
            if r == 0 {
                return Ok(unsafe { info.si_pid() } != 0);
            }
            let e = io::Error::last_os_error();
            if e.kind() != io::ErrorKind::Interrupted {
                return Err(e);
            }
        }
    }
    /// The original exit status is retained even when leftover descendants
    /// need to be terminated. A successful wrapper's children no longer own
    /// its media pipe after this returns.
    pub(super) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        if let Some(s) = self.status {
            return Ok(Some(s));
        }
        #[cfg(unix)]
        {
            if !self.unix_exited()? {
                return Ok(None);
            }
            // Direct child is a retained zombie: no process-group-ID reuse.
            self.kill_unix_group();
            let status = self.child.wait()?;
            self.status = Some(status);
            Ok(Some(status))
        }
        #[cfg(not(unix))]
        {
            let status = self.child.try_wait()?;
            if let Some(s) = status {
                self.status = Some(s);
                #[cfg(windows)]
                self.close_job();
            }
            Ok(status)
        }
    }
    #[cfg(unix)]
    fn kill_unix_group(&self) {
        // process_group(0) installed a private group at spawn, not a shared
        // caller group. The owned direct child has not been reaped.
        if let Ok(pid) = i32::try_from(self.child.id()) {
            if pid > 0 {
                unsafe {
                    libc::kill(-pid, libc::SIGKILL);
                }
            }
        }
    }
    #[cfg(windows)]
    fn close_job(&mut self) {
        if let Some(job) = self.job.take() {
            windows::terminate(&job);
            drop(job);
        }
    }
    pub(super) fn stop(&mut self) {
        if self.status.is_some() {
            return;
        }
        #[cfg(unix)]
        {
            // A successful waitid means the child still belongs to us,
            // either running or an unreaped zombie. Never kill a group if
            // another wait/reaper has already taken our direct child.
            if self.unix_exited().is_ok() {
                self.kill_unix_group();
                let _ = self.child.kill();
            }
        }
        #[cfg(windows)]
        {
            self.close_job();
            let _ = self.child.kill();
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = self.child.kill();
        }
        if let Ok(s) = self.child.wait() {
            self.status = Some(s);
        }
    }
}
impl Drop for OwnedChild {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(windows)]
mod windows {
    // Win32 declarations from jobapi2.h, winnt.h, tlhelp32.h and
    // processthreadsapi.h. The checked C layout is deliberately narrow;
    // std OwnedHandle closes every non-inheritable kernel handle on unwind.
    // https://learn.microsoft.com/windows/win32/procthread/job-objects
    // https://learn.microsoft.com/windows/win32/api/jobapi2/nf-jobapi2-assignprocesstojobobject
    // https://learn.microsoft.com/windows/win32/procthread/process-creation-flags
    use std::{
        ffi::c_void,
        io,
        mem::{size_of, zeroed},
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::Child,
        ptr,
    };
    type Handle = *mut c_void;
    type Bool = i32;
    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: i32 = 9;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x2000;
    pub(super) const CREATE_SUSPENDED: u32 = 0x00000004;
    pub(super) const CREATE_NO_WINDOW: u32 = 0x08000000;
    const TH32CS_SNAPTHREAD: u32 = 0x00000004;
    const THREAD_SUSPEND_RESUME: u32 = 0x0002;
    const THREAD_QUERY_LIMITED_INFORMATION: u32 = 0x0800;
    const ERROR_NO_MORE_FILES: i32 = 18;
    #[repr(C)]
    struct BasicLimit {
        per_process_time: i64,
        per_job_time: i64,
        limit_flags: u32,
        minimum_working_set: usize,
        maximum_working_set: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }
    #[repr(C)]
    struct IoCounters {
        read_operations: u64,
        write_operations: u64,
        other_operations: u64,
        read_bytes: u64,
        write_bytes: u64,
        other_bytes: u64,
    }
    #[repr(C)]
    struct ExtendedLimit {
        basic: BasicLimit,
        io: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory: usize,
        peak_job_memory: usize,
    }
    #[cfg(target_pointer_width = "64")]
    const _: () = assert!(size_of::<BasicLimit>() == 64 && size_of::<ExtendedLimit>() == 144);
    #[repr(C)]
    struct ThreadEntry {
        size: u32,
        usage: u32,
        id: u32,
        owner_pid: u32,
        base_priority: i32,
        delta_priority: i32,
        flags: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateJobObjectW(attributes: *const c_void, name: *const u16) -> Handle;
        fn SetInformationJobObject(
            job: Handle,
            class: i32,
            information: *const c_void,
            len: u32,
        ) -> Bool;
        fn AssignProcessToJobObject(job: Handle, process: Handle) -> Bool;
        fn TerminateJobObject(job: Handle, exit_code: u32) -> Bool;
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> Handle;
        fn Thread32First(snapshot: Handle, entry: *mut ThreadEntry) -> Bool;
        fn Thread32Next(snapshot: Handle, entry: *mut ThreadEntry) -> Bool;
        fn OpenThread(access: u32, inherit: Bool, id: u32) -> Handle;
        fn GetProcessIdOfThread(thread: Handle) -> u32;
        fn ResumeThread(thread: Handle) -> u32;
        #[cfg(test)]
        fn OpenProcess(access: u32, inherit: Bool, pid: u32) -> Handle;
        #[cfg(test)]
        fn WaitForSingleObject(handle: Handle, millis: u32) -> u32;
    }
    fn own(raw: Handle) -> io::Result<OwnedHandle> {
        if raw.is_null() || raw as isize == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
    }
    pub(super) fn new_job() -> io::Result<OwnedHandle> {
        let job = own(unsafe { CreateJobObjectW(ptr::null(), ptr::null()) })?;
        let mut limits: ExtendedLimit = unsafe { zeroed() };
        limits.basic.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if unsafe {
            SetInformationJobObject(
                job.as_raw_handle(),
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
                (&limits as *const ExtendedLimit).cast(),
                size_of::<ExtendedLimit>() as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }
    fn initial_thread(pid: u32) -> io::Result<OwnedHandle> {
        // The process was created suspended; its initial thread cannot have
        // started other threads. Find exactly that PID in the thread snapshot.
        // https://learn.microsoft.com/windows/win32/toolhelp/traversing-the-thread-list
        let snap = own(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) })?;
        let mut entry: ThreadEntry = unsafe { zeroed() };
        entry.size = size_of::<ThreadEntry>() as u32;
        if unsafe { Thread32First(snap.as_raw_handle(), &mut entry) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut found = None;
        loop {
            if entry.size < 16 {
                return Err(io::Error::other("short Windows THREADENTRY32"));
            }
            if entry.owner_pid == pid {
                if found.replace(entry.id).is_some() {
                    return Err(io::Error::other(
                        "suspended child has multiple initial threads",
                    ));
                }
            }
            entry.size = size_of::<ThreadEntry>() as u32;
            if unsafe { Thread32Next(snap.as_raw_handle(), &mut entry) } == 0 {
                let e = io::Error::last_os_error();
                if e.raw_os_error() != Some(ERROR_NO_MORE_FILES) {
                    return Err(e);
                }
                break;
            }
        }
        let id =
            found.ok_or_else(|| io::Error::other("suspended child initial thread not found"))?;
        let thread = own(unsafe {
            OpenThread(
                THREAD_SUSPEND_RESUME | THREAD_QUERY_LIMITED_INFORMATION,
                0,
                id,
            )
        })?;
        if unsafe { GetProcessIdOfThread(thread.as_raw_handle()) } != pid {
            return Err(io::Error::other("initial thread identity changed"));
        }
        Ok(thread)
    }
    pub(super) fn attach_and_resume(job: &OwnedHandle, child: &Child) -> io::Result<()> {
        if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let thread = initial_thread(child.id())?;
        let prior = unsafe { ResumeThread(thread.as_raw_handle()) };
        if prior == u32::MAX {
            return Err(io::Error::last_os_error());
        }
        if prior != 1 {
            return Err(io::Error::other(format!(
                "unexpected initial suspend count {prior}"
            )));
        }
        Ok(())
    }
    pub(super) fn terminate(job: &OwnedHandle) {
        unsafe {
            TerminateJobObject(job.as_raw_handle(), 1);
        }
    }
    #[cfg(test)]
    pub(super) fn assert_exited(pid: u32) {
        const SYNCHRONIZE: u32 = 0x00100000;
        const WAIT_OBJECT_0: u32 = 0;
        const ERROR_INVALID_PARAMETER: i32 = 87;
        match own(unsafe { OpenProcess(SYNCHRONIZE, 0, pid) }) {
            Ok(process) => assert_eq!(
                unsafe { WaitForSingleObject(process.as_raw_handle(), 2000) },
                WAIT_OBJECT_0,
                "process {pid} still alive"
            ),
            Err(e) => assert_eq!(
                e.raw_os_error(),
                Some(ERROR_INVALID_PARAMETER),
                "cannot verify exit: {e}"
            ),
        }
    }
}
#[cfg(test)]
pub(super) fn assert_exited(pid: u32, allow_nonchild_zombie: bool) {
    #[cfg(windows)]
    {
        let _ = allow_nonchild_zombie;
        windows::assert_exited(pid);
    }
    #[cfg(unix)]
    {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            let live = unsafe { libc::kill(pid as libc::pid_t, 0) } == 0;
            if !live && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
                return;
            }
            #[cfg(target_os = "linux")]
            if allow_nonchild_zombie {
                if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
                    if stat
                        .rsplit_once(") ")
                        .is_some_and(|(_, tail)| tail.starts_with("Z "))
                    {
                        return;
                    }
                }
            }
            if std::time::Instant::now() >= until {
                panic!("owned child {pid} did not exit/reap")
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}
