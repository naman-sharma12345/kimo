//! Native portable sidecar for tests only. Each stub has its own configured
//! JSON and argument log; the compiled executable does no speech inference.
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
};

pub fn make(dir: &Path, tag: &str, auto_lang: &str, template: &str) -> (PathBuf, PathBuf) {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    let executable = BUILT.get_or_init(|| {
        let src = dir.join("native_whisper_fixture.rs");
        let exe = dir.join(format!(
            "native_whisper_fixture{}",
            std::env::consts::EXE_SUFFIX
        ));
        std::fs::write(&src, include_str!("native_whisper_stub_main.rs")).unwrap();
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let r = Command::new(rustc)
            .arg("--edition=2021")
            .arg(&src)
            .args(["-C", "debuginfo=0", "-o"])
            .arg(&exe)
            .output()
            .expect("native Rust test compiler");
        assert!(
            r.status.success(),
            "native speech fixture compilation: {}",
            String::from_utf8_lossy(&r.stderr)
        );
        exe
    });
    let bin = dir.join(format!(
        "whisper_fixture_{tag}{}",
        std::env::consts::EXE_SUFFIX
    ));
    let log = bin.with_extension("args");
    std::fs::copy(executable, &bin).unwrap();
    std::fs::write(bin.with_extension("auto-lang"), auto_lang).unwrap();
    // Parse our own fixture response before handing it to the child.
    let _: serde_json::Value = serde_json::from_str(template).expect("valid fixture JSON");
    std::fs::write(bin.with_extension("response"), template).unwrap();
    let _ = std::fs::remove_file(&log);
    (bin, log)
}
