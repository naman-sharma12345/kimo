//! Optional CP2/3/4 review evidence. Keep the historical Linux folder, use
//! the host's temporary directory on other platforms, and pass native Path
//! arguments to FFmpeg (no UTF-8 conversion or shell quoting).
use kimo_core::effects::Frame;
use std::{io::Write, path::Path};

pub fn enabled() -> bool {
    std::env::var_os("KIMO_SDF_FRAMES").is_some()
}
pub fn dump(frame: &Frame, relative: &str) {
    let path = std::env::temp_dir().join("pm3-frames").join(relative);
    write_png(frame, &path);
}
fn write_png(frame: &Frame, path: &Path) {
    std::fs::create_dir_all(path.parent().expect("SDF evidence parent")).unwrap();
    let rgba = kimo_core::render::to_rgba8_tpdf(frame);
    let size = format!("{}x{}", frame.w, frame.h);
    let mut child = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-s",
            &size,
            "-i",
            "-",
            "-frames:v",
            "1",
            "-threads",
            "1",
        ])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("FFmpeg for requested SDF evidence");
    let write = child.stdin.take().expect("FFmpeg stdin").write_all(&rgba);
    let status = child.wait().expect("reap FFmpeg after SDF frame write");
    write.expect("write SDF frame bytes");
    assert!(status.success(), "FFmpeg did not write {}", path.display());
    println!("SDF evidence: {}", path.display());
}
#[cfg(test)]
#[test]
fn optional_png_dump_accepts_native_unicode_path() {
    // All 3 integration test binaries include this helper, so use the PID
    // for uniqueness and only run the optional FFmpeg proof when requested.
    if !enabled() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("kimo-sdf-évidence-{}", std::process::id()));
    let path = dir.join("frame-é.png");
    let frame = Frame::new(3, 2);
    write_png(&frame, &path);
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    std::fs::remove_dir_all(dir).unwrap();
}
