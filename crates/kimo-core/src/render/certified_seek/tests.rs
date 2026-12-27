use super::*;
use crate::commands::{dispatch, Session};
use serde_json::json;
use std::{
    fs,
    io::Write,
    sync::atomic::{AtomicU64, Ordering},
};
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let p = std::env::temp_dir().join(format!(
                "kimo-certified-seek-tests-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&p) {
                Ok(()) => return Self(p),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{e}"),
            }
        }
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
const FPS: f64 = 30000. / 1001.;
fn fixture(path: &Path, gop: usize, vfr: bool) {
    fixture_variant(path, gop, vfr, false)
}
fn fixture_variant(path: &Path, gop: usize, vfr: bool, flip: bool) {
    let filter = match (vfr, flip) {
        (true, true) => "select=not(eq(n\\,93)),hflip,setsar=1",
        (true, false) => "select=not(eq(n\\,93)),setsar=1",
        (false, true) => "hflip,setsar=1",
        _ => "setsar=1",
    };
    let out = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=96x64:r=30000/1001:d=12",
            "-vf",
            filter,
            "-filter_threads",
            "1",
            "-an",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-crf",
            "18",
            "-g",
            &gop.to_string(),
            "-bf",
            "2",
            "-sc_threshold",
            "0",
            "-threads:v",
            "1",
            "-x264-params",
            "colorprim=bt709:transfer=bt709:colormatrix=bt709:open-gop=0",
            "-color_range",
            "tv",
            "-colorspace",
            "bt709",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-chroma_sample_location",
            "left",
            "-video_track_timescale",
            "30000",
            "-enc_time_base",
            "1001:30000",
            "-fps_mode",
            "passthrough",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
fn call(s: &mut Session, name: &str, a: Value) -> Value {
    dispatch(s, name, &a).unwrap_or_else(|e| panic!("{name}: {e}"))
}
fn project(path: &Path) -> (Project, Clip) {
    let mut s = Session::new();
    call(
        &mut s,
        "new_project",
        json!({"width":128,"height":80,"fps":FPS}),
    );
    let asset = call(&mut s, "import_media", json!({"path":path}))["asset_id"].clone();
    let track = call(&mut s, "add_track", json!({}))["track_id"].clone();
    call(
        &mut s,
        "add_clip",
        json!({"track_id":track,"source_type":"media","asset_id":asset,"start":0.,"duration":10.0}),
    );
    let c = (*s.project.tracks[0].clips[0]).clone();
    (s.project, c)
}
fn baseline(p: &Project, c: &Clip, path: &Path, a: usize, n: usize, strict: bool) -> Vec<u8> {
    let r = decode_grid_at(
        p,
        c,
        path.to_str().unwrap(),
        a,
        n,
        None,
        false,
        16 << 20,
        strict,
        FPS,
        false,
    )
    .unwrap();
    assert_eq!(r.first, a);
    assert_eq!(r.len(), n);
    r.buf
}
#[test]
fn actual_original_bframe_windows_match_exact_canonical_grid_and_trim() {
    let t = Temp::new();
    let path = t.path("closed-gop.mp4");
    fixture(&path, 60, false);
    let (p, mut c) = project(&path);
    // Canonical CUDA output is not replaced by a CPU fast candidate. CPU
    // candidate oracle below is valid only when the canonical route is CPU.
    if crate::hw::nvdec_for(path.to_str().unwrap()) {
        return;
    }
    let fs = p.width as usize * p.height as usize * 4;
    let fit = clip_fit_filter(p.width, p.height, 0., p.linear());
    for source_in in [0., 3. * 1001. / 30000.] {
        c.in_point = source_in;
        // Non-monotonic windows and a window straddling a GOP boundary.
        for (a, n) in [(180, 7), (63, 12), (315, 5), (177, 10), (120, 9)] {
            let Attempt::Exact(raw) =
                try_decode(&p, &c, path.to_str().unwrap(), a, n, &fit, fs, FPS)
            else {
                panic!("eligible closed GOP window {a} at trim {source_in} not certified")
            };
            let canonical = baseline(&p, &c, &path, a, n, true);
            assert_eq!(raw, canonical, "candidate at {a}, in {source_in}");
            assert_eq!(
                baseline(&p, &c, &path, a, n, false),
                canonical,
                "ordinary native route at {a}, in {source_in}"
            );
        }
    }
    // Exact NTSC native frame one is not a whole microsecond source seek;
    // do not guess its legacy input decode phase.
    c.in_point = 1001. / 30000.;
    assert!(matches!(
        try_decode(&p, &c, path.to_str().unwrap(), 120, 5, &fit, fs, FPS),
        Attempt::NotAdmitted
    ));
    assert_eq!(
        baseline(&p, &c, &path, 120, 5, false),
        baseline(&p, &c, &path, 120, 5, true)
    );
}
#[test]
fn actual_original_uncertified_vfr_and_no_idr_window_retain_canonical_route() {
    let t = Temp::new();
    let vfr = t.path("vfr.mp4");
    fixture(&vfr, 60, true);
    let (p, c) = project(&vfr);
    let fit = clip_fit_filter(p.width, p.height, 0., p.linear());
    let fs = p.width as usize * p.height as usize * 4;
    assert!(matches!(
        try_decode(&p, &c, vfr.to_str().unwrap(), 120, 8, &fit, fs, FPS),
        Attempt::NotAdmitted
    ));
    assert_eq!(
        baseline(&p, &c, &vfr, 120, 8, false),
        baseline(&p, &c, &vfr, 120, 8, true)
    );
    let long = t.path("long-gop.mp4");
    fixture(&long, 180, false);
    let (p, c) = project(&long);
    // Complete CFR inventory but no later IDR before this deep window.
    // Candidate is unavailable, canonical still has to cover the entire
    // certified requested window rather than clamping a short candidate.
    assert!(matches!(
        try_decode(&p, &c, long.to_str().unwrap(), 90, 12, &fit, fs, FPS),
        Attempt::CanonicalRequired
    ));
    assert_eq!(
        baseline(&p, &c, &long, 90, 12, false),
        baseline(&p, &c, &long, 90, 12, true)
    );
}
#[test]
fn complete_source_hash_rekeys_seek_proof_and_native_candidate_audit_is_strict() {
    let t = Temp::new();
    let path = t.path("with-padding.mp4");
    fixture(&path, 60, false);
    // A benign padding atom permits real same-size/same-mtime mutation
    // without changing the valid MP4 packet clock or native picture words.
    let mut f = fs::OpenOptions::new().append(true).open(&path).unwrap();
    f.write_all(b"\0\0\0\x0cfree1234").unwrap();
    drop(f);
    let rate = craft_timeline::time::FrameRate::new(30000, 1001);
    let path = path.canonicalize().unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    let snap1 = Snapshot::capture(&path, deadline).unwrap();
    let fp1 = &snap1.original_fp;
    let proof1 = acquire(&path, &snap1, rate, deadline).unwrap();
    let again = acquire(&path, &snap1, rate, deadline).unwrap();
    assert!(Arc::ptr_eq(&again, &proof1));
    let mt = fs::metadata(&path).unwrap().modified().unwrap();
    let original_bytes = fs::read(&path).unwrap();
    let mut bytes = original_bytes.clone();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    fs::write(&path, &bytes).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(mt))
        .unwrap();
    let snap2 = Snapshot::capture(&path, deadline).unwrap();
    let fp2 = &snap2.original_fp;
    assert_eq!(fp1.stamp, fp2.stamp);
    assert_ne!(fp1.sha256, fp2.sha256);
    let proof2 = acquire(&path, &snap2, rate, deadline).unwrap();
    assert!(!Arc::ptr_eq(&proof1, &proof2));
    assert_eq!((proof1.step, proof1.frames), (proof2.step, proof2.frames));
    assert!(is_idr(&[0, 0, 0, 2, 0x65, 0x80]));
    assert!(!is_idr(&[0, 0, 0, 2, 0x41, 0x80]));
    assert!(!is_idr(&[0, 0, 0, 3, 0x65, 0x80]));
    let raw = b"abcdefgh";
    let start = proof2.step * 120;
    let h = |i: usize| crate::deps::sha256_hex(&raw[i * 4..(i + 1) * 4]);
    let text = format!(
        "#hash: SHA256\n#tb 0: {}/{}\n0,{start},{start},{},4,{}\n0,{},{},{},4,{}\n",
        proof2.tb_num,
        proof2.tb_den,
        proof2.step,
        h(0),
        start + proof2.step,
        start + proof2.step,
        proof2.step,
        h(1)
    );
    assert!(audit(&text, raw, 4, start, 2, &proof2).is_ok());
    assert!(audit(&text, raw, 4, start + 1, 2, &proof2).is_err());
    assert!(audit(&text, &raw[..4], 4, start, 2, &proof2).is_err());
    assert!(audit(&text.replace(&h(1), &h(0)), raw, 4, start, 2, &proof2).is_err());
    // The real mutated source has a new proof; an already admitted old
    // identity cannot publish a candidate even with identical clock/words.
    let fit = clip_fit_filter(128, 80, 0., false);
    assert!(candidate(&path, &snap1, &proof1, 180, 3, &fit, 128 * 80 * 4, deadline).is_err());
    let expected =
        decode_snapshot_candidate(&snap1, &proof1, 180, 3, &fit, 128 * 80 * 4, deadline).unwrap();
    // Deterministic transient-path substitution: both sources have the
    // same exact CFR clock and dimensions but different native pixels.
    // While the original path contains B, the actual proof decoder and
    // IDR reader must still read private A, never B's matching PTS.
    let different = t.path("different-same-clock.mp4");
    fixture_variant(&different, 60, false, true);
    fs::write(&path, fs::read(&different).unwrap()).unwrap();
    let b = Snapshot::capture(&path, deadline).unwrap();
    let proof_b = acquire(&path, &b, rate, deadline).unwrap();
    assert_ne!(
        decode_snapshot_candidate(&b, &proof_b, 180, 3, &fit, 128 * 80 * 4, deadline).unwrap(),
        expected
    );
    assert_eq!(
        decode_snapshot_candidate(&snap1, &proof1, 180, 3, &fit, 128 * 80 * 4, deadline).unwrap(),
        expected
    );
    assert!(snap1.verify_original(&path, deadline).is_err());
    fs::write(&path, &original_bytes).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(mt))
        .unwrap();
    assert_eq!(
        candidate(&path, &snap1, &proof1, 180, 3, &fit, 128 * 80 * 4, deadline).unwrap(),
        expected
    );
    let private = snap1.root.0.clone();
    drop(snap1);
    assert!(!private.exists(), "snapshot directory left behind");
}
#[test]
fn certified_snapshot_reader_refuses_growth_truncation_oversize_and_nonregular() {
    let t = Temp::new();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut input = std::io::Cursor::new(b"abcdef".as_slice());
    let mut output = Vec::new();
    assert!(copy_hash_exact(&mut input, Some(&mut output), 4, deadline).is_err());
    assert_eq!(input.position(), 5);
    assert!(output.len() <= 4);
    let mut input = std::io::Cursor::new(b"ab".as_slice());
    assert!(copy_hash_exact(&mut input, None, 4, deadline).is_err());
    let too_big = t.path("oversize.mp4");
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&too_big)
        .unwrap()
        .set_len(MAX_SOURCE_BYTES + 1)
        .unwrap();
    assert!(Snapshot::capture(&too_big, deadline).is_err());
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let link = t.path("alias.mp4");
        std::os::unix::fs::symlink(&too_big, &link).unwrap();
        assert!(open_regular(&link).is_err());
        let fifo = t.path("fifo.mp4");
        let raw = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(raw.as_ptr(), 0o600) }, 0);
        assert!(open_regular(&fifo).is_err());
    }
}

#[test]
fn ffv1_snapshot_preserves_fixed_matroska_member_and_removes_readonly_file() {
    let t = Temp::new();
    let source = t.path("ffv1.mkv");
    // Small independently authored actual lossless RGB picture member.
    let authored = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "testsrc=s=64x48:r=25:d=0.12",
            "-filter_threads",
            "1",
            "-pix_fmt",
            "bgr0",
            "-c:v",
            "ffv1",
            "-threads:v",
            "1",
        ])
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        authored.status.success(),
        "{}",
        String::from_utf8_lossy(&authored.stderr)
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    let snapshot = Snapshot::capture_ffv1(&source, deadline).unwrap();
    assert_eq!(snapshot.member().file_name().unwrap(), "source.mkv");
    assert_eq!(
        fs::read(snapshot.member()).unwrap(),
        fs::read(&source).unwrap()
    );
    snapshot.verify_snapshot(deadline).unwrap();
    snapshot.verify_original(&source, deadline).unwrap();
    let private = snapshot.root.0.clone();
    drop(snapshot);
    assert!(!private.exists());
    assert!(Snapshot::capture_ffv1(&t.path("movie.mp4"), deadline).is_err());
}
