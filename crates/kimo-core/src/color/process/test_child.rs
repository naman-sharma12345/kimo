use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
    time::{Duration, Instant},
};

/// Compile once with the same installed Rust toolchain that builds the test
/// suite; no POSIX shell, MSYS path conversion, optional Python or downloaded
/// executable. Test helper starts quickly enough to write an actual PID before
/// the deadline even on a busy Windows runner.
fn binary() -> &'static Path {
    static FIXTURE: OnceLock<PathBuf> = OnceLock::new();
    FIXTURE.get_or_init(|| {
        let dir =
            std::env::temp_dir().join(format!("kimo-native-child-fixture-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("fixture.rs");
        std::fs::write(&src, include_str!("fixture_child.rs")).unwrap();
        let exe = dir.join(if cfg!(windows) {
            "fixture.exe"
        } else {
            "fixture"
        });
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let out = Command::new(rustc)
            .arg("--edition=2021")
            .arg(&src)
            .arg("-o")
            .arg(&exe)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "compile native process fixture: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        exe
    })
}
pub(crate) fn command(mode: &str) -> Command {
    let mut cmd = Command::new(binary());
    cmd.arg(mode);
    cmd
}
pub(crate) const STALL_DEADLINE: Duration = Duration::from_millis(750);
pub(crate) const MAX_REAP: Duration = Duration::from_secs(4);
pub(crate) fn assert_reaped(pid: u32) {
    super::owned_child::assert_exited(pid, false)
}
pub(crate) fn assert_marker_reaped(path: &Path) {
    let pid = std::fs::read_to_string(path)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert_reaped(pid);
    std::fs::remove_file(path).unwrap();
}
#[test]
fn capture_tree_timeout_kills_real_descendant_holding_pipe() {
    let parent = std::env::temp_dir().join(format!("kimo-tree-parent-{}", std::process::id()));
    let child = parent.with_extension("child");
    // An unrelated live process must remain alive throughout the cancellation;
    // its own test guard terminates/reaps it even if an assertion unwinds.
    struct Unrelated(std::process::Child);
    impl Drop for Unrelated {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut unrelated = Unrelated(
        command("sleep")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let mut cmd = command("tree");
    cmd.arg(&parent).arg(&child);
    let now = Instant::now();
    let error = super::capture(&mut cmd, 1024, STALL_DEADLINE).unwrap_err();
    assert!(error.contains("deadline"), "{error}");
    assert!(now.elapsed() < MAX_REAP);
    assert!(
        unrelated.0.try_wait().unwrap().is_none(),
        "cancellation killed an unrelated child"
    );
    assert_marker_reaped(&parent);
    let pid = std::fs::read_to_string(&child)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    super::owned_child::assert_exited(pid, true);
    std::fs::remove_file(child).unwrap();
}

#[test]
fn child_exit_with_live_descendant_does_not_block_stderr_join() {
    let parent = std::env::temp_dir().join(format!("kimo-tree-exit-parent-{}", std::process::id()));
    let child = parent.with_extension("child");
    let mut cmd = command("tree-exit");
    cmd.arg(&parent).arg(&child);
    let now = Instant::now();
    let error = super::wait_command(&mut cmd, Duration::from_secs(3)).unwrap_err();
    assert!(error.contains("wrapper failure with descendant"), "{error}");
    assert!(!error.contains("deadline"), "{error}");
    assert!(now.elapsed() < MAX_REAP);
    assert_marker_reaped(&parent);
    let pid = std::fs::read_to_string(&child)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    super::owned_child::assert_exited(pid, true);
    std::fs::remove_file(child).unwrap();
}
